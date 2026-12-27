//! 菜单项。`Action`、`Link` 与 `Popconfirm` 只补 `role="menuitem"`、`tabindex="-1"` 与菜单 class，渲染、授权、禁用与确认仍走它们自己的路径；分组与子菜单在没有可见子项时整体不渲染。

use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure, SchemaComponent};
use crate::sdui::{
    Action, AttrBag, Link, Popconfirm, PostForm, PreEscaped, RenderSink, RenderSsr, view,
};

const ITEM_CLASS: &str = "kxed-menu-item";

/// Action、Link、PostForm 与 Popconfirm 远大于其余变体，装箱后 `Vec<MenuItem>` 不必按它们对齐。
enum Kind {
    Action(Box<Action>),
    Link(Box<Link>),
    PostForm(Box<PostForm>),
    Popconfirm(Box<Popconfirm>),
    Group(Closure<String>, Vec<MenuItem>),
    Submenu(Box<Submenu>),
    Divider,
}

struct Submenu {
    label: Closure<String>,
    icon: Option<Closure<PreEscaped<String>>>,
    items: Vec<MenuItem>,
}

pub struct MenuItem {
    kind: Kind,
    shortcut: Option<Closure<String>>,
    record: Option<std::sync::Arc<serde_json::Value>>,
}

enum Piece {
    Row(String),
    Divider,
}

impl MenuItem {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            shortcut: None,
            record: None,
        }
    }

    /// 页头菜单里的 Record 动作按所属记录求值，不影响同一菜单的其他项。
    #[cfg(feature = "fly")]
    pub(crate) fn for_record(mut self, record: Option<std::sync::Arc<serde_json::Value>>) -> Self {
        self.record = record;
        self
    }

    /// 菜单项形态的 action：事件、参数、确认弹窗、`visible`、`authorize` 与 `disabled` 全部沿用。
    pub fn action(action: Action) -> Self {
        let mut action = action
            .extra_attribute("role", "menuitem")
            .extra_attribute("tabindex", "-1")
            .class(ITEM_CLASS);
        action.chrome_mut().menu_item = true;
        Self::new(Kind::Action(Box::new(action)))
    }

    /// 导航菜单项，沿用 `Link` 的 scheme 白名单与 `data-livecell-navigate`。
    pub fn link(link: Link) -> Self {
        let mut link = link
            .extra_attribute("role", "menuitem")
            .extra_attribute("tabindex", "-1")
            .class(ITEM_CLASS);
        link.chrome_mut().menu_item = true;
        Self::new(Kind::Link(Box::new(link)))
    }

    /// 原生 POST 表单提交菜单项（如带 CSRF 令牌的一键退出登录）。
    pub fn post_form(form: PostForm) -> Self {
        let form = form
            .extra_attribute("role", "menuitem")
            .extra_attribute("tabindex", "-1")
            .class(ITEM_CLASS)
            .form_class("kxed-menu-form");
        Self::new(Kind::PostForm(Box::new(form)))
    }

    /// 在菜单项内就地确认的危险操作：触发按钮是菜单项，确认面板贴着它弹出，菜单保持打开，动作成功完成后面板与菜单一起收起。授权、`visible` 与禁用沿用 `Popconfirm` 自身。
    pub fn popconfirm(popconfirm: Popconfirm) -> Self {
        // 菜单面板在确认期间隐藏，气泡落在菜单项正下方、取代菜单的位置，不压住左右相邻的行。
        let mut popconfirm = popconfirm
            .placement(crate::sdui::OverlayPlacement::Bottom)
            .extra_attribute("role", "menuitem")
            .extra_attribute("tabindex", "-1")
            .class(ITEM_CLASS);
        popconfirm.chrome.menu_item = true;
        Self::new(Kind::Popconfirm(Box::new(popconfirm)))
    }

    /// 带标题的分组，渲染成 `role="group"` 并以标题命名。
    pub fn group(
        label: impl IntoClosure<String>,
        items: impl IntoIterator<Item = MenuItem>,
    ) -> Self {
        Self::new(Kind::Group(
            label.into_closure(),
            items.into_iter().collect(),
        ))
    }

    /// 一层子菜单。子菜单里的项仍按本类型渲染，再嵌套的子菜单同样可用，但交互只按一层设计。
    pub fn submenu(
        label: impl IntoClosure<String>,
        items: impl IntoIterator<Item = MenuItem>,
    ) -> Self {
        Self::new(Kind::Submenu(Box::new(Submenu {
            label: label.into_closure(),
            icon: None,
            items: items.into_iter().collect(),
        })))
    }

    pub fn divider() -> Self {
        Self::new(Kind::Divider)
    }

    /// 子菜单触发项的图标。Action 与 Link 的图标用它们自己的 `icon`。
    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        if let Kind::Submenu(submenu) = &mut self.kind {
            submenu.icon = Some(icon.into_closure());
        }
        self
    }

    /// 危险项：Action、Link 与 Popconfirm 换成 `Color::Danger`，菜单样式据此显示危险色。
    pub fn danger(self) -> Self {
        let kind = match self.kind {
            Kind::Action(action) => Kind::Action(Box::new((*action).color(Color::Danger))),
            Kind::Link(link) => Kind::Link(Box::new((*link).color(Color::Danger))),
            Kind::PostForm(form) => Kind::PostForm(Box::new((*form).color(Color::Danger))),
            Kind::Popconfirm(popconfirm) => {
                Kind::Popconfirm(Box::new((*popconfirm).color(Color::Danger)))
            }
            other => other,
        };
        Self {
            kind,
            shortcut: self.shortcut,
            record: self.record,
        }
    }

    /// 快捷键提示，右侧显示并写进 `aria-keyshortcuts`。它只是提示，真正的快捷键仍由 `Action::keybinding` 注册，文字按 ARIA 写法给出，例如 `Control+Shift+S`。
    pub fn shortcut(self, shortcut: impl IntoClosure<String>) -> Self {
        let shortcut = shortcut.into_closure();
        let kind = match self.kind {
            Kind::Action(action) => Kind::Action(Box::new(
                (*action).extra_attribute("aria-keyshortcuts", shortcut.clone()),
            )),
            Kind::Link(link) => Kind::Link(Box::new(
                (*link).extra_attribute("aria-keyshortcuts", shortcut.clone()),
            )),
            Kind::PostForm(form) => Kind::PostForm(Box::new(
                (*form).extra_attribute("aria-keyshortcuts", shortcut.clone()),
            )),
            Kind::Popconfirm(popconfirm) => Kind::Popconfirm(Box::new(
                (*popconfirm).extra_attribute("aria-keyshortcuts", shortcut.clone()),
            )),
            other => other,
        };
        Self {
            kind,
            shortcut: Some(shortcut),
            record: self.record,
        }
    }

    fn scoped<'b>(&'b self, ctx: &'b ClosureCtx<'_>) -> ClosureCtx<'b> {
        let record = self.record.as_deref();
        record.map_or(*ctx, |record| ctx.for_action_record(record))
    }

    fn is_danger(&self, ctx: &ClosureCtx<'_>) -> bool {
        let ctx = &self.scoped(ctx);
        match &self.kind {
            Kind::Action(action) => action.is_danger(ctx),
            Kind::Link(link) => link.is_danger(ctx),
            Kind::PostForm(form) => form.is_danger(ctx),
            // 只看菜单项自己的颜色：确认键缺省就是红色，算进来会把每个带确认的橙色、普通项都当成危险项，在它前面插分隔线。
            Kind::Popconfirm(popconfirm) => popconfirm.chrome.color.get(ctx) == Color::Danger,
            _ => false,
        }
    }

    fn render(&self, ctx: &ClosureCtx<'_>, id: &str, sink: &mut RenderSink<'_>) -> Option<Piece> {
        let ctx = &self.scoped(ctx);
        let html = match &self.kind {
            Kind::Divider => return Some(Piece::Divider),
            Kind::Group(label, items) => return group(label, items, ctx, id, sink),
            Kind::Submenu(submenu) => return submenu.render(ctx, id, sink),
            Kind::Action(action) => sink.capture(|s| action.render_with_context(ctx, s)),
            Kind::Link(link) => sink.capture(|s| link.render_with_context(ctx, s)),
            Kind::PostForm(form) => sink.capture(|s| form.render_with_context(ctx, s)),
            Kind::Popconfirm(popconfirm) => sink.capture(|s| popconfirm.render_schema(ctx, s)),
        };
        (!html.is_empty()).then(|| Piece::Row(self.row(&html, ctx, sink)))
    }

    fn row(&self, item: &str, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) -> String {
        let mut attrs = AttrBag::new();
        if let Kind::Popconfirm(popconfirm) = &self.kind {
            let action = serde_json::to_string(&popconfirm.action_name(ctx))
                .expect("action name serializes");
            attrs = attrs.attr(
                "x-on:kxed:message-completed.dot.window",
                format!("completed($event, {action})"),
            );
        }
        let shortcut = self
            .shortcut
            .as_ref()
            .map(|shortcut| shortcut.get(ctx))
            .filter(|shortcut| !shortcut.is_empty());
        let data_shortcut = shortcut.as_ref().map(|_| "");
        sink.capture(|sink| {
            view! {
                <div class="kxed-menu-row" role="none" ..&attrs data-shortcut={data_shortcut}>
                    {PreEscaped(item)}
                    @if let Some(shortcut) = &shortcut {
                        <kbd class="kxed-menu-shortcut" aria-hidden="true">{shortcut.as_str()}</kbd>
                    }
                </div>
            }
            .render_to(sink);
        })
    }
}

/// 渲染一层菜单项。被隐藏的项不留痕迹，首尾与连续的分隔线随之折叠，危险项前自动补分隔线与常规项隔离。
pub(super) fn render_items(
    items: &[MenuItem],
    ctx: &ClosureCtx<'_>,
    prefix: &str,
    sink: &mut RenderSink<'_>,
) {
    let mut rendered = false;
    let mut pending_divider = false;
    let mut prev_was_danger = false;
    for (index, item) in items.iter().enumerate() {
        match item.render(ctx, &format!("{prefix}-{index}"), sink) {
            None => {}
            Some(Piece::Divider) => pending_divider = rendered,
            Some(Piece::Row(html)) => {
                let is_danger = item.is_danger(ctx);
                if pending_divider || (is_danger && rendered && !prev_was_danger) {
                    view! {
                        <div class="kxed-menu-divider" role="separator"></div>
                    }
                    .render_to(sink);
                    pending_divider = false;
                }
                sink.buf.push_raw(&html);
                rendered = true;
                prev_was_danger = is_danger;
            }
        }
    }
}

fn group(
    label: &Closure<String>,
    items: &[MenuItem],
    ctx: &ClosureCtx<'_>,
    id: &str,
    sink: &mut RenderSink<'_>,
) -> Option<Piece> {
    let rows_html = sink.capture(|s| render_items(items, ctx, id, s));
    if rows_html.is_empty() {
        return None;
    }
    let heading_id = format!("{id}-label");
    let label_text = label.get(ctx);

    let html = sink.capture(|sink| {
        view! {
            <div class="kxed-menu-group" role="group" aria-labelledby={&heading_id}>
                <div id={&heading_id} class="kxed-menu-heading" role="presentation">{&label_text}</div>
                {PreEscaped(&rows_html)}
            </div>
        }
        .render_to(sink);
    });
    Some(Piece::Row(html))
}

impl Submenu {
    fn render(&self, ctx: &ClosureCtx<'_>, id: &str, sink: &mut RenderSink<'_>) -> Option<Piece> {
        let rows_html = sink.capture(|s| render_items(&self.items, ctx, id, s));
        if rows_html.is_empty() {
            return None;
        }

        let trigger_id = format!("{id}-trigger");
        let icon_html = self.icon.as_ref().map(|icon| icon.get(ctx));
        let label_text = self.label.get(ctx);
        let transition_attrs = DROPDOWN_TRANSITION
            .iter()
            .fold(AttrBag::new(), |bag, &(name, value)| bag.attr(name, value));
        let html = sink.capture(|s| s.render(view! {
            <div
                class="kxed-menu-row kxed-menu-sub"
                role="none"
                x-data="kxedSubmenu()"
                x-on:mouseenter="sub=true"
                x-on:mouseleave="sub=false"
            >
                <button
                    type="button"
                    id={&trigger_id}
                    class={format!("{ITEM_CLASS} kxed-menu-subtrigger")}
                    role="menuitem"
                    tabindex="-1"
                    aria-haspopup="menu"
                    aria-controls={id}
                    x-bind:aria-expanded="sub ? 'true' : 'false'"
                    x-on:click="expand($event)"
                    x-on:keydown.arrow-right.prevent="expand($event)"
                >
                    @if let Some(icon) = &icon_html {
                        <span class={ElementKind::BUTTON_SECTION.default_classes()} aria-hidden="true">{icon}</span>
                    }
                    <span class="kxed-menu-label">{&label_text}</span>
                    <span class="kxed-menu-chevron" aria-hidden="true"></span>
                </button>
                <div
                    id={id}
                    class="kxed-menu-panel kxed-menu-submenu"
                    role="menu"
                    aria-labelledby={&trigger_id}
                    tabindex="-1"
                    x-show="sub"
                    x-cloak=""
                    x-on:keydown.escape="escape($event)"
                    x-on:keydown.arrow-left="back($event)"
                    ..&transition_attrs
                >
                    {PreEscaped(&rows_html)}
                </div>
            </div>
        }));
        Some(Piece::Row(html))
    }
}
