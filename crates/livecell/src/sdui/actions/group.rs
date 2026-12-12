//! action 分组：一组 action 收进以分组 chrome 为触发按钮的 `Menu`，页头与表格行的「更多」因此是同一个组件。分组本身也是 action，可见性与授权不成立时整组不渲染，组内每个 action 再各自判定。

use super::builders::{action_chrome_builders, action_control_builders};
use super::chrome::ActionChrome;
use super::Action;
use crate::sdui::menu::{Menu, MenuItem, MenuPlacement};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{push_assets, HtmlBuffer, Lazy, RenderSink, RenderSsr};

/// 菜单面板相对触发按钮的对齐方向。分组按它选 `MenuPlacement`；账户菜单与租户切换的面板仍用 `style` 给出的 inline 定位，`End` 是它们的默认定位，因此不写样式。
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
            chrome: ActionChrome::new(crate::sdui::i18n::msg("sdui-actions")),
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

    /// 直接平铺全部 action，不要触发按钮与面板。
    pub fn inline(self) -> Self {
        self.inline_if(true)
    }

    pub fn inline_if(mut self, inline: impl IntoClosure<bool>) -> Self {
        let inline = inline.into_closure();
        self.dropdown = Closure::new(move |ctx| !inline.get(ctx));
        self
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

    /// 前 `visible` 个可见 action 平铺，其余收进以分组 chrome 为触发按钮的 `Menu`；被 `visible` 或 `authorize` 隐藏的 action 不占名额，设置后忽略 `dropdown` 与 `inline`。
    pub fn overflow(mut self, visible: usize) -> Self {
        self.overflow = Some(visible);
        self
    }

    /// 全部 action 收进一个 `role="menu"` 菜单，与默认的 dropdown 形态相同。
    pub fn menu(self) -> Self {
        self.overflow(0)
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.chrome.is_rendered(ctx) {
            return;
        }
        if let Some(visible) = self.overflow {
            self.render_overflow(ctx, visible, sink);
            return;
        }
        if self.dropdown.get(ctx) {
            self.render_overflow(ctx, 0, sink);
            return;
        }
        let items = Lazy::new(|sink: &mut RenderSink<'_>| {
            for action in &self.actions {
                action.render_with_context(ctx, sink);
            }
        });
        crate::view! {
            <div class={ElementKind::ACTION_GROUP.default_classes()}>{items}</div>
        }
        .render_to(sink);
        push_assets(sink, &self.chrome.assets);
    }

    fn render_overflow(&self, ctx: &ClosureCtx<'_>, visible: usize, sink: &mut RenderSink<'_>) {
        let mut inline = Vec::new();
        let mut folded = Vec::new();
        for action in &self.actions {
            if inline.len() < visible {
                let mut buf = HtmlBuffer::new();
                {
                    let mut action_sink = RenderSink::new(&mut buf, sink.assets);
                    action.render_with_context(ctx, &mut action_sink);
                }
                let rendered = buf.into_string();
                if !rendered.is_empty() {
                    inline.push(rendered);
                }
            } else if action.chrome().is_rendered(ctx) {
                folded.push(MenuItem::action(action.clone()));
            }
        }
        let livecell_key = self
            .key
            .as_ref()
            .map(|key| format!("action-group:{}", key.get(ctx)));
        let menu = (!folded.is_empty()).then(|| {
            let mut menu = Menu::from_chrome(self.chrome.clone())
                .items(folded)
                .placement(self.alignment.menu_placement());
            if let Some(key) = &self.key {
                menu = menu.key(format!("action-group-{}", key.get(ctx)));
            }
            menu
        });
        let body = Lazy::new(|sink: &mut RenderSink<'_>| {
            for item in &inline {
                sink.buf.push_raw(item);
            }
            if let Some(menu) = &menu {
                menu.render_with_context(ctx, sink);
            }
        });
        crate::view! {
            <div class={ElementKind::ACTION_GROUP.default_classes()} data-livecell-key=livecell_key>
                {body}
            </div>
        }
        .render_to(sink);
        push_assets(sink, &self.chrome.assets);
    }
}

action_chrome_builders!(ActionGroup);
action_control_builders!(ActionGroup);
