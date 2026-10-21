//! Menu：触发按钮加 `role="menu"` 下拉面板，对标 Ant Dropdown 与 Mantine Menu。菜单项复用
//! `Action` 与 `Link` 的渲染、授权、禁用与确认；开合归 runtime 的 `kxedMenu` 与 `kxedSubmenu` 组件，
//! 同层方向键漫游归 browser `menu` 扩展。

mod item;
#[cfg(test)]
mod tests;

pub use item::MenuItem;

use crate::actions::chrome::ActionChrome;
use crate::overlay::{state_key, DROPDOWN_TRANSITION};
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent, Size};
use crate::{Action, Html, HtmlButton, HtmlDiv, Link, Popconfirm, ToHtml};

const TRIGGER: ElementKind = ElementKind::new("kxed-menu-trigger");
pub(crate) const TRIGGER_REF: &str = "kxedMenuTrigger";
pub(crate) const PANEL_REF: &str = "kxedMenuPanel";
/// 用户菜单与租户切换器也用这一份开合状态，键盘行为与 Menu 相同。
pub(crate) const STATE: &str = "kxedMenu({trigger: 'kxedMenuTrigger', panel: 'kxedMenuPanel'})";

/// 面板相对触发按钮的位置。面板不用 transform 定位：菜单项里的确认弹窗是 `position: fixed`，
/// 祖先带 transform 时弹窗会被限制在面板里；开合的缩放只在过渡阶段存在。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuPlacement {
    BottomStart,
    #[default]
    BottomEnd,
    TopStart,
    TopEnd,
}

impl MenuPlacement {
    pub const fn token(self) -> &'static str {
        match self {
            Self::BottomStart => "bottom-start",
            Self::BottomEnd => "bottom-end",
            Self::TopStart => "top-start",
            Self::TopEnd => "top-end",
        }
    }
}

pub(crate) fn menu_style() -> crate::Style {
    crate::style!(file: "assets/menu.css")
}

pub struct Menu {
    chrome: ActionChrome,
    trigger: Option<Closure<Html>>,
    key: Option<Closure<String>>,
    items: Vec<MenuItem>,
    placement: MenuPlacement,
}

impl Menu {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self::from_chrome(ActionChrome::new(label))
    }

    /// 用一份既有 chrome 造菜单，`ActionGroup` 的折叠菜单据此沿用分组自己的触发按钮外观。
    pub fn from_chrome(chrome: ActionChrome) -> Self {
        Self {
            chrome,
            trigger: None,
            key: None,
            items: Vec::new(),
            placement: MenuPlacement::default(),
        }
    }

    /// 用任意节点作触发器，例如头像。节点放进一个无按钮样式的 `<button>`，自身不能再含可交互元素；
    /// 菜单文字改作触发按钮的 `aria-label`。
    pub fn trigger(mut self, content: impl IntoClosure<Html>) -> Self {
        self.trigger = Some(content.into_closure());
        self.chrome.hidden_label = Closure::value(true);
        self
    }

    /// 页面上的唯一标识，决定面板 id 与 morph 身份。默认取触发按钮文字；表格每行一个菜单时必须给出不同的 key。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn item(mut self, item: MenuItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = MenuItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn action(self, action: Action) -> Self {
        self.item(MenuItem::action(action))
    }

    pub fn link(self, link: Link) -> Self {
        self.item(MenuItem::link(link))
    }

    pub fn popconfirm(self, popconfirm: Popconfirm) -> Self {
        self.item(MenuItem::popconfirm(popconfirm))
    }

    pub fn divider(self) -> Self {
        self.item(MenuItem::divider())
    }

    pub fn group(
        self,
        label: impl IntoClosure<String>,
        items: impl IntoIterator<Item = MenuItem>,
    ) -> Self {
        self.item(MenuItem::group(label, items))
    }

    pub fn submenu(
        self,
        label: impl IntoClosure<String>,
        items: impl IntoIterator<Item = MenuItem>,
    ) -> Self {
        self.item(MenuItem::submenu(label, items))
    }

    pub fn placement(mut self, placement: MenuPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    /// 没有任何可见菜单项时连触发按钮也不渲染，用户不会点开一个空菜单。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(ctx) {
            return Html::default();
        }
        let label = self.chrome.label_text(ctx);
        let key = self.key.as_ref().map_or(label, |key| key.get(ctx));
        let token = state_key(&key, "menu");
        let panel_id = format!("kxed-menu-{token}");
        let rows = item::render_items(&self.items, ctx, &panel_id);
        if rows.is_empty() {
            return Html::default();
        }
        let trigger_id = format!("{panel_id}-trigger");
        let mut panel = HtmlDiv::new()
            .id(&panel_id)
            .class("kxed-menu-panel")
            .data("placement", self.placement.token())
            .role("menu")
            .aria("labelledby", &trigger_id)
            .tabindex(-1)
            .attr("x-ref", PANEL_REF)
            .attr("x-show", "open")
            .attr("x-cloak", "");
        // 菜单项与触发按钮取同一档，子菜单继承根面板的档位。
        if let Some(size) = self.chrome.size.get(ctx).data_value() {
            panel = panel.data(Size::DATA, size);
        }
        for (name, value) in DROPDOWN_TRANSITION {
            panel = panel.attr(name, value);
        }
        let panel = panel.children(rows);
        let tooltip_key = format!("{panel_id}-tooltip");
        let menu = HtmlDiv::new()
            .class("kxed-menu")
            .data("livecell-menu", "")
            .data("livecell-key", format!("menu:{token}"))
            .attr("x-data", STATE)
            .attr("x-on:click.outside", "close()")
            .attr("x-on:click", "select($event)")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr("x-on:keydown.tab", "tab($event)")
            .child(self.trigger_html(ctx, &trigger_id, &panel_id, &tooltip_key))
            .child(panel)
            .to_html()
            .style(menu_style())
            .with_assets(&self.chrome.assets);
        self.chrome.wrap_dropdown_tooltip(ctx, &tooltip_key, menu)
    }

    fn trigger_html(
        &self,
        ctx: &ClosureCtx<'_>,
        trigger_id: &str,
        panel_id: &str,
        tooltip_key: &str,
    ) -> Html {
        let (attributes, content) = match &self.trigger {
            Some(content) => (
                self.chrome
                    .attributes(ctx, TRIGGER)
                    .boolean("disabled", self.chrome.disabled.get(ctx)),
                content.get(ctx),
            ),
            None => (
                self.chrome
                    .control_attributes(ctx, ElementKind::BUTTON)
                    .class(TRIGGER.default_classes()),
                self.chrome.content(ctx),
            ),
        };
        let attributes = match self.chrome.dropdown_tooltip_id(ctx, tooltip_key) {
            Some(id) => attributes.aria("describedby", id),
            None => attributes,
        };
        HtmlButton::new()
            .with_attributes(attributes)
            .r#type("button")
            .id(trigger_id)
            .aria("haspopup", "menu")
            .aria("controls", panel_id)
            .attr("x-ref", TRIGGER_REF)
            .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
            .attr("x-on:click", "toggle()")
            .attr("x-on:keydown.arrow-down.prevent", "openAt(false)")
            .attr("x-on:keydown.arrow-up.prevent", "openAt(true)")
            .child(content)
            .to_html()
    }
}

impl SchemaComponent for Menu {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}

crate::action_chrome_builders!(Menu);
crate::action_control_builders!(Menu);
