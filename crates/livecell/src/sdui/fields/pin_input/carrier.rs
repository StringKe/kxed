//! PinInput 与 MaskInput 共用的属性拆分：可见输入框只是编辑面，wire 契约挂在承载整值的隐藏载体上，由 browser runtime 的 pin-mask 插件改写载体后派发 input。

use crate::sdui::schema::PreparedField;
use crate::sdui::{Html, HtmlAttributes, HtmlInput, Style, ToHtml};

const WIRE: [&str; 7] = [
    "data-livecell-rules",
    "data-livecell-model",
    "data-livecell-bind",
    "data-livecell-events",
    "data-livecell-debounce",
    "data-livecell-throttle",
    "data-livecell-restore",
];

/// 载体不可见也不可聚焦：约束属性留在它身上会让原生表单校验卡在一个无法聚焦的控件上。
const VISIBLE_ONLY: [&str; 24] = [
    "class",
    "placeholder",
    "autofocus",
    "title",
    "inputmode",
    "required",
    "aria-required",
    "aria-invalid",
    "aria-describedby",
    "minlength",
    "maxlength",
    "min",
    "max",
    "step",
    "pattern",
    "data-livecell-on-click",
    "data-livecell-on-dblclick",
    "data-livecell-on-submit",
    "data-livecell-on-input",
    "data-livecell-on-change",
    "data-livecell-on-focus",
    "data-livecell-on-blur",
    "data-livecell-on-keydown",
    "data-livecell-on-keyup",
];

pub(in crate::sdui::fields) fn style() -> Style {
    crate::sdui::style!(file: "assets/pin-mask.css")
}

pub(in crate::sdui::fields) fn visible_attributes(prepared: &PreparedField<'_>) -> HtmlAttributes {
    WIRE.iter()
        .fold(prepared.control_attributes(), |attributes, name| {
            attributes.without(name)
        })
        .data("livecell-invalid-for", &prepared.name)
}

/// 载体是带 `hidden` 的 text input 而不是 `type=hidden`：表单态恢复按 value 与 defaultValue 判脏，给 `type=hidden` 写 value 会同时改掉 defaultValue，用户改动就永远判不出来。
pub(in crate::sdui::fields) fn carrier(prepared: &PreparedField<'_>, value: &str) -> Html {
    let attributes = VISIBLE_ONLY
        .iter()
        .fold(prepared.control_attributes(), |attributes, name| {
            attributes.without(name)
        });
    HtmlInput::new()
        .with_attributes(attributes)
        .id(format!("{}-value", prepared.name))
        .r#type("text")
        .name(&prepared.name)
        .value(value)
        .hidden(true)
        .data("kxed-carrier", "")
        .to_html()
}
