//! Alpine 作用域外壳。modal 的开合状态与快捷键的 `$refs` 查找都需要一个 `x-data` 边界，
//! 没有这两者时 action 就是一个裸按钮，不多包一层。

use crate::{Html, HtmlDiv, ToHtml};

pub(super) struct Scope<'a> {
    /// `x-data` 的初始状态字面量。
    pub state: &'a str,
    /// morph 用的稳定标识，只有配了 modal 的 action 需要。
    pub key: Option<&'a str>,
    pub keydown: Option<(String, String)>,
    pub keybinding_hint: Option<String>,
}

impl<'a> Scope<'a> {
    pub fn new(state: &'a str) -> Self {
        Self {
            state,
            key: None,
            keydown: None,
            keybinding_hint: None,
        }
    }

    pub fn key(mut self, key: &'a str) -> Self {
        self.key = Some(key);
        self
    }

    pub fn keyboard(mut self, keydown: Option<(String, String)>, hint: Option<String>) -> Self {
        self.keydown = keydown;
        self.keybinding_hint = hint;
        self
    }

    pub fn wrap(self, body: Html) -> Html {
        let mut wrapper = HtmlDiv::new()
            .class("kxed-action")
            .attr("x-data", self.state)
            .child(body);
        if let Some(key) = self.key {
            wrapper = wrapper.data("livecell-key", format!("action:{key}"));
        }
        if let Some((directive, expression)) = self.keydown {
            wrapper = wrapper.attr(directive, expression);
        }
        if let Some(hint) = self.keybinding_hint {
            wrapper = wrapper.data("livecell-keybinding", hint);
        }
        wrapper.to_html()
    }
}
