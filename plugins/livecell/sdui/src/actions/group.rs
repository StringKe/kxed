//! action 分组：一组 action 收进一个下拉面板，触发按钮与面板共用一个 Alpine 作用域。
//! 分组本身也是 action，可见性与授权不成立时整组不渲染，组内每个 action 再各自判定。

use super::builders::{action_chrome_builders, action_control_builders};
use super::chrome::ActionChrome;
use super::Action;
use crate::menu::{Menu, MenuItem, MenuPlacement};
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Button, Html, HtmlDiv, ToHtml};

/// 下拉面板相对触发按钮的对齐方向。对齐是每个分组一个取值，写成 inline style，
/// 不为两个取值新增 utility class；`End` 与 `actions.css` 的默认定位一致，因此不写样式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActionGroupAlignment {
    #[default]
    End,
    Start,
}

impl ActionGroupAlignment {
    pub const fn style(self) -> Option<&'static str> {
        match self {
            Self::End => None,
            Self::Start => Some("inset-inline-start:0;inset-inline-end:auto"),
        }
    }

    const fn menu_placement(self) -> MenuPlacement {
        match self {
            Self::End => MenuPlacement::BottomEnd,
            Self::Start => MenuPlacement::BottomStart,
        }
    }
}

/// 面板是 disclosure 而不是 menu：组内是普通按钮与链接，按 Tab 顺序可达，
/// 声明 menu 语义却不给 menuitem 与方向键模型，读屏会读出空菜单。
const TRIGGER_REF: &str = "kxedActionGroupTrigger";
const STATE: &str = "kxedDisclosure({trigger: 'kxedActionGroupTrigger'})";
// 不拦截冒泡：面板里 action 的确认框挂在 window 上听 Escape，两层一起收起。
const ESCAPE_EXPRESSION: &str = "open ? dismiss() : null";

pub struct ActionGroup {
    chrome: ActionChrome,
    actions: Vec<Action>,
    key: Option<Closure<String>>,
    dropdown: Closure<bool>,
    alignment: ActionGroupAlignment,
    overflow: Option<usize>,
}

impl ActionGroup {
    pub fn make(actions: impl IntoIterator<Item = Action>) -> Self {
        Self {
            chrome: ActionChrome::new(crate::i18n::msg("sdui-actions")),
            actions: actions.into_iter().collect(),
            key: None,
            dropdown: Closure::value(true),
            alignment: ActionGroupAlignment::default(),
            overflow: None,
        }
    }

    pub fn action(mut self, action: Action) -> Self {
        self.actions.push(action);
        self
    }

    pub fn actions(mut self, actions: impl IntoIterator<Item = Action>) -> Self {
        self.actions.extend(actions);
        self
    }

    /// 分组在页面上的稳定标识，morph 据此保住展开状态。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn dropdown(mut self, dropdown: impl IntoClosure<bool>) -> Self {
        self.dropdown = dropdown.into_closure();
        self
    }

    /// 直接平铺全部 action，不要触发按钮与面板。
    pub fn inline(self) -> Self {
        self.dropdown(false)
    }

    pub fn alignment(mut self, alignment: ActionGroupAlignment) -> Self {
        self.alignment = alignment;
        self
    }

    pub fn align_end(self) -> Self {
        self.alignment(ActionGroupAlignment::End)
    }

    pub fn align_start(self) -> Self {
        self.alignment(ActionGroupAlignment::Start)
    }

    /// 前 `visible` 个可见 action 平铺，其余收进以分组 chrome 为触发按钮的 `Menu`。
    /// 被 `visible` 或 `authorize` 隐藏的 action 不占名额；设置后 `dropdown` 与 `inline` 不再生效。
    pub fn overflow(mut self, visible: usize) -> Self {
        self.overflow = Some(visible);
        self
    }

    /// 全部 action 收进一个 `role="menu"` 菜单，表格行操作用它。
    pub fn menu(self) -> Self {
        self.overflow(0)
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(ctx) {
            return Html::default();
        }
        if let Some(visible) = self.overflow {
            return self.render_overflow(ctx, visible);
        }
        let items = Html::fragment(
            self.actions
                .iter()
                .map(|action| action.render_with_context(ctx)),
        );
        if !self.dropdown.get(ctx) {
            return HtmlDiv::new()
                .class(ElementKind::ACTION_GROUP.default_classes())
                .child(items)
                .to_html()
                .with_assets(&self.chrome.assets);
        }
        let mut wrapper = HtmlDiv::new()
            .class(ElementKind::ACTION_GROUP.default_classes())
            .attr("x-data", STATE)
            .attr("x-on:keydown.escape", ESCAPE_EXPRESSION)
            .child(self.trigger(ctx))
            .child(self.panel(items));
        if let Some(key) = &self.key {
            wrapper = wrapper.data("livecell-key", format!("action-group:{}", key.get(ctx)));
        }
        wrapper.to_html().with_assets(&self.chrome.assets)
    }

    fn trigger(&self, ctx: &ClosureCtx<'_>) -> Html {
        Button::from_chrome(self.chrome.clone())
            .class(ElementKind::ACTION_GROUP_TRIGGER.default_classes())
            .alpine("x-ref", TRIGGER_REF)
            .alpine("x-bind:aria-expanded", "open")
            .alpine("x-on:click", "toggle()")
            .render_with_context(ctx)
    }

    fn panel(&self, items: Html) -> HtmlDiv {
        let mut panel = HtmlDiv::new()
            .class(ElementKind::ACTION_GROUP_PANEL.default_classes())
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr("x-on:click.outside", "close()")
            .child(items);
        if let Some(style) = self.alignment.style() {
            panel = panel.attr("style", style);
        }
        panel
    }

    fn render_overflow(&self, ctx: &ClosureCtx<'_>, visible: usize) -> Html {
        let mut inline = Vec::new();
        let mut folded = Vec::new();
        for action in &self.actions {
            let html = action.render_with_context(ctx);
            if html.__rendered().is_empty() {
                continue;
            }
            if inline.len() < visible {
                inline.push(html);
            } else {
                folded.push(MenuItem::action(action.clone()));
            }
        }
        let mut wrapper = HtmlDiv::new()
            .class(ElementKind::ACTION_GROUP.default_classes())
            .children(inline);
        if let Some(key) = &self.key {
            wrapper = wrapper.data("livecell-key", format!("action-group:{}", key.get(ctx)));
        }
        if !folded.is_empty() {
            let mut menu = Menu::from_chrome(self.chrome.clone())
                .items(folded)
                .placement(self.alignment.menu_placement());
            if let Some(key) = &self.key {
                menu = menu.key(format!("action-group-{}", key.get(ctx)));
            }
            wrapper = wrapper.child(menu.render_with_context(ctx));
        }
        wrapper.to_html().with_assets(&self.chrome.assets)
    }
}

action_chrome_builders!(ActionGroup);
action_control_builders!(ActionGroup);
