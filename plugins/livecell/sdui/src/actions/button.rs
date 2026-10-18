//! 按钮：action 家族里唯一真正写出 `<button>` 的类型。`Action` 与 `ActionGroup`
//! 都把自己的 chrome 交给它渲染，外观、授权与内容排布因此只有一套实现。

use super::builders::{action_chrome_builders, action_control_builders};
use super::chrome::ActionChrome;
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Html, HtmlButton, ToHtml};
use serde_json::Value;

pub struct Button {
    chrome: ActionChrome,
    action: Closure<String>,
    button_type: Closure<String>,
    arguments: Closure<Vec<Value>>,
    metadata: Closure<Value>,
}

impl Button {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self::from_chrome(ActionChrome::new(label))
    }

    /// 用一份既有 chrome 造按钮，持有 chrome 的 action 类型据此复用同一条渲染路径。
    pub fn from_chrome(chrome: ActionChrome) -> Self {
        Self {
            chrome,
            action: Closure::value(String::new()),
            button_type: Closure::value("button".to_string()),
            arguments: Closure::value(Vec::new()),
            metadata: Closure::value(Value::Object(Default::default())),
        }
    }

    pub fn action(mut self, action: impl IntoClosure<String>) -> Self {
        self.action = action.into_closure();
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

    pub fn button_type(mut self, button_type: impl IntoClosure<String>) -> Self {
        self.button_type = button_type.into_closure();
        self
    }

    pub fn submit(self) -> Self {
        self.button_type("submit")
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let button = self.render_control(ctx);
        if button.__rendered().is_empty() {
            return button;
        }
        self.chrome.with_tooltip(ctx, button)
    }

    /// 不带悬停说明的按钮。带 modal 的 Action 把说明包在整个 action 外壳上，触发按钮的 `x-ref` 才留在外壳的作用域里。
    pub(crate) fn render_control(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(ctx) {
            return Html::default();
        }
        let mut button = HtmlButton::new()
            .with_attributes(self.chrome.control_attributes(ctx, ElementKind::BUTTON))
            .r#type(self.button_type.get(ctx))
            .child(self.chrome.content(ctx));
        let action = self.action.get(ctx);
        if !action.is_empty() {
            button = button.data("livecell-click", action);
            button = self.call_data(button, ctx);
        }
        button.to_html().with_assets(&self.chrome.assets)
    }

    /// 调用参数与元数据只在真的有动作名时写出，纯装饰按钮不带任何 wire 属性。
    fn call_data(&self, mut button: HtmlButton, ctx: &ClosureCtx<'_>) -> HtmlButton {
        let arguments = self.arguments.get(ctx);
        if !arguments.is_empty() {
            button = button.data(
                "livecell-params",
                serde_json::to_string(&arguments).expect("button arguments serialize"),
            );
        }
        let metadata = self.metadata.get(ctx);
        if metadata
            .as_object()
            .is_some_and(|values| !values.is_empty())
        {
            button = button.data(
                "livecell-metadata",
                serde_json::to_string(&metadata).expect("button metadata serializes"),
            );
        }
        button
    }
}

action_chrome_builders!(Button);
action_control_builders!(Button);
