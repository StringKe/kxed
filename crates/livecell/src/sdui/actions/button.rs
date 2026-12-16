//! 按钮：action 家族里唯一真正写出 `<button>` 的类型。`Action` 与 `ActionGroup` 都把自己的 chrome 交给它渲染，外观、授权与内容排布因此只有一套实现。

use super::builders::{action_chrome_builders, action_control_builders};
use super::chrome::ActionChrome;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, RenderSsr};
use serde_json::Value;

/// 按钮外观按 Mantine Button：变体默认 `Filled`、颜色默认 `Primary`，两者互相独立；中性按钮写 `.variant_default()`。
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

    pub fn arguments(mut self, arguments: impl IntoClosure<Vec<Value>>) -> Self {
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if let Some(control) = self.control(ctx) {
            self.chrome.wrap_tooltip(ctx, control, sink);
        }
    }

    /// 不带悬停说明的按钮。带 modal 的 Action 把说明包在整个 action 外壳上，触发按钮的 `x-ref` 才留在外壳的作用域里。
    pub(crate) fn control(&self, ctx: &ClosureCtx<'_>) -> Option<impl RenderSsr + '_> {
        if !self.chrome.is_rendered(ctx) {
            return None;
        }
        let mut attrs = self
            .chrome
            .control_attributes(ctx, ElementKind::BUTTON)
            .attr("type", self.button_type.get(ctx));
        let action = self.action.get(ctx);
        if !action.is_empty() {
            attrs = attrs.data("livecell-click", action);
            attrs = self.call_data(attrs, ctx);
        }
        let content = self.chrome.content(ctx);
        Some((
            crate::view! { <button ..attrs>{content}</button> },
            &self.chrome.assets,
        ))
    }

    /// 调用参数与元数据只在真的有动作名时写出，纯装饰按钮不带任何 wire 属性。
    fn call_data(&self, mut attrs: AttrBag, ctx: &ClosureCtx<'_>) -> AttrBag {
        let arguments = self.arguments.get(ctx);
        if !arguments.is_empty() {
            attrs = attrs.data(
                "livecell-params",
                serde_json::to_string(&arguments).expect("button arguments serialize"),
            );
        }
        let metadata = self.metadata.get(ctx);
        if metadata
            .as_object()
            .is_some_and(|values| !values.is_empty())
        {
            attrs = attrs.data(
                "livecell-metadata",
                serde_json::to_string(&metadata).expect("button metadata serializes"),
            );
        }
        attrs
    }
}

action_chrome_builders!(Button);
action_control_builders!(Button);

/// 只放图标的按钮，照 Mantine ActionIcon：默认 `Filled`、主色、md 档（28px），尺寸 `Xs` 到 `Xl` 为 18/22/28/34/44px，`InputXs` 到 `InputXl` 与同名按钮、输入等高（30/36/42/50/60px）。
/// 产物是画成 ActionIcon 的 `Button`，变体、颜色、禁用、忙碌、tooltip、badge 与位置默认都和按钮同一套；表格行内默认 subtle sm，页头默认 default input-sm。
pub struct ActionIcon;

impl ActionIcon {
    /// `label` 只写进 `aria-label`，图标对读屏隐藏。
    pub fn make(
        label: impl IntoClosure<String>,
        icon: impl IntoClosure<crate::sdui::PreEscaped<String>>,
    ) -> Button {
        let mut chrome = ActionChrome::new(label);
        chrome.hidden_label = Closure::value(true);
        chrome.icon = Some(icon.into_closure());
        Button::from_chrome(chrome)
    }
}
