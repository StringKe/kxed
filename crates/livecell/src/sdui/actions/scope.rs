//! action 外壳。modal 的开合状态需要一个 `x-data` 边界，快捷键只需要一处挂提示；两者都没有时 action 就是一个裸按钮，不多包一层。

use crate::sdui::{write_el, AttrBag, AttrBagExt, RenderSink};

pub(super) struct Scope<'a> {
    /// `x-data` 的组件调用，只有配了 modal 的 action 需要。
    pub state: Option<String>,
    /// morph 用的稳定标识，只有配了 modal 的 action 需要。
    pub key: Option<&'a str>,
    pub keybinding_hint: Option<String>,
}

impl<'a> Scope<'a> {
    pub fn new(state: Option<String>) -> Self {
        Self {
            state,
            key: None,
            keybinding_hint: None,
        }
    }

    pub fn key(mut self, key: &'a str) -> Self {
        self.key = Some(key);
        self
    }

    pub fn keyboard(mut self, hint: Option<String>) -> Self {
        self.keybinding_hint = hint;
        self
    }

    pub fn wrap(self, sink: &mut RenderSink<'_>, body: impl FnOnce(&mut RenderSink<'_>)) {
        let mut attrs = AttrBag::new().class("kxed-action");
        if let Some(state) = self.state {
            attrs = attrs.attr("x-data", state);
        }
        if let Some(key) = self.key {
            attrs = attrs.data("livecell-key", format!("action:{key}"));
        }
        if let Some(hint) = self.keybinding_hint {
            attrs = attrs.data("livecell-keybinding", hint);
        }
        write_el(sink, "div", &attrs, body);
    }
}
