//! action 分组：一组 action 收进一个下拉面板，触发按钮与面板共用一个 Alpine 作用域。
//! 分组本身也是 action，可见性与授权不成立时整组不渲染，组内每个 action 再各自判定。

use super::builders::{action_chrome_builders, action_control_builders};
use super::chrome::ActionChrome;
use super::Action;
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
}

/// 面板是 disclosure 而不是 menu：组内是普通按钮与链接，按 Tab 顺序可达，
/// 声明 menu 语义却不给 menuitem 与方向键模型，读屏会读出空菜单。
const TRIGGER_REF: &str = "kxedActionGroupTrigger";
const ESCAPE_EXPRESSION: &str = "if (open) { open=false; $refs.kxedActionGroupTrigger?.focus() }";

pub struct ActionGroup {
    chrome: ActionChrome,
    actions: Vec<Action>,
    key: Option<Closure<String>>,
    dropdown: Closure<bool>,
    alignment: ActionGroupAlignment,
}

impl ActionGroup {
    pub fn make(actions: impl IntoIterator<Item = Action>) -> Self {
        Self {
            chrome: ActionChrome::new("Actions"),
            actions: actions.into_iter().collect(),
            key: None,
            dropdown: Closure::value(true),
            alignment: ActionGroupAlignment::default(),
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(ctx) {
            return Html::default();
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
            .attr("x-data", "{open:false}")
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
            .alpine("x-on:click", "open=!open")
            .render_with_context(ctx)
    }

    fn panel(&self, items: Html) -> HtmlDiv {
        let mut panel = HtmlDiv::new()
            .class(ElementKind::ACTION_GROUP_PANEL.default_classes())
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr("x-on:click.outside", "open=false")
            .child(items);
        if let Some(style) = self.alignment.style() {
            panel = panel.attr("style", style);
        }
        panel
    }
}

action_chrome_builders!(ActionGroup);
action_control_builders!(ActionGroup);
