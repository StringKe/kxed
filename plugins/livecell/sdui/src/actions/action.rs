//! action：一次命名调用加上它的全部外观、授权与确认配置。渲染成一个按钮，
//! 需要 modal 开合状态时再套一层 Alpine 作用域，把确认框与触发点放进同一个 `$refs` 域。

use super::builders::action_builders;
use super::chrome::ActionChrome;
use super::keybinding::TRIGGER_REF;
use super::modal::{Modal, OPEN_EXPRESSION, SCOPE_STATE};
use super::scope::Scope;
use crate::schema::{Closure, ClosureCtx, IntoClosure, SchemaSource};
use crate::{Button, Html};
use serde_json::Value;

#[derive(Clone)]
pub struct Action {
    name: Closure<String>,
    chrome: ActionChrome,
    modal: Option<Modal>,
    key: Option<Closure<String>>,
    arguments: Closure<Vec<Value>>,
    metadata: Closure<Value>,
}

impl Action {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            chrome: ActionChrome::new(crate::i18n::msg("sdui-action")),
            modal: None,
            key: None,
            arguments: Closure::value(Vec::new()),
            metadata: Closure::value(Value::Object(Default::default())),
        }
    }

    /// 应用层组合动作时绑定实际事件，外观与 modal 配置可以独立复用。
    pub fn action(mut self, name: impl IntoClosure<String>) -> Self {
        self.name = name.into_closure();
        self
    }

    /// 本 action 在页面上的唯一标识，同时是 modal 表单的 store 命名段。默认取动作名，
    /// 同一个动作在一页里出现多次时必须给出不同的 key。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn arguments(mut self, arguments: impl IntoIterator<Item = Value>) -> Self {
        self.arguments = Closure::value(arguments.into_iter().collect());
        self
    }

    pub fn arguments_with(mut self, arguments: impl IntoClosure<Vec<Value>>) -> Self {
        self.arguments = arguments.into_closure();
        self
    }

    pub fn metadata(mut self, metadata: impl IntoClosure<Value>) -> Self {
        self.metadata = metadata.into_closure();
        self
    }

    /// 本 action 的 key。handler 用它配合 `modal_field` 拼出 modal 表单的 field path。
    pub fn resolved_key(&self, context: &ClosureCtx<'_>) -> String {
        match &self.key {
            Some(key) => key.get(context),
            None => self.name.get(context),
        }
    }

    /// modal 表单的 schema，没有 modal 时为 `None`。handler 据此派生 `Validator` 与 `Dehydrator`。
    pub fn modal_form(&self) -> Option<SchemaSource> {
        self.modal
            .as_ref()
            .map(|modal| modal.schema_source().clone())
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(context) {
            return Html::default();
        }
        let name = self.name.get(context);
        let arguments = self.arguments.get(context);
        let metadata = self.metadata.get(context);
        let shortcut = self.chrome.shortcut_bindings();
        let hint = shortcut.as_ref().and(self.chrome.keybinding_hint());
        let mut trigger = Button::from_chrome(self.chrome.clone());
        if let Some(bindings) = &shortcut {
            trigger = trigger.extra_attribute("data-livecell-shortcut", bindings.clone());
        }
        let Some(modal) = &self.modal else {
            let button = trigger
                .action(name)
                .arguments(arguments)
                .metadata(metadata)
                .render_with_context(context);
            if hint.is_none() {
                return button;
            }
            return Scope::new(None).keyboard(hint).wrap(button);
        };
        let key = self.resolved_key(context);
        let body = Html::fragment([
            trigger
                .alpine("x-ref", TRIGGER_REF)
                .alpine("x-on:click", OPEN_EXPRESSION)
                .render_with_context(context),
            modal.render_with_context(context, &key, &name, arguments, metadata),
        ]);
        Scope::new(Some(SCOPE_STATE.to_string()))
            .key(&key)
            .keyboard(hint)
            .wrap(body)
    }
}

action_builders!(Action);
