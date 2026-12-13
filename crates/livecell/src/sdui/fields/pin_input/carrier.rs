//! PinInput 与 MaskInput 共用的属性拆分：可见输入框只是编辑面，wire 契约挂在承载整值的隐藏载体上，由 browser runtime 的 pin-mask 插件改写载体后派发 input。

use crate::sdui::schema::PreparedField;
use crate::sdui::{view, AttrBag, AttrBagExt, RenderSink, Style};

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

pub(in crate::sdui::fields) fn without_attrs(bag: &AttrBag, names: &[&str]) -> AttrBag {
    let mut out = AttrBag::new();
    for (k, v) in bag.entries() {
        if names.iter().any(|name| name == k) {
            continue;
        }
        match v {
            Some(val) => out.push_attr(k.clone(), val.clone()),
            None => out = out.bool_attr(k.clone(), true),
        }
    }
    out
}

pub(in crate::sdui::fields) fn visible_attributes(prepared: &PreparedField<'_>) -> AttrBag {
    without_attrs(&prepared.control_attributes(), &WIRE)
        .data("livecell-invalid-for", &prepared.name)
}

/// 载体是带 `hidden` 的 text input 而不是 `type=hidden`：表单态恢复按 value 与 defaultValue 判脏，给 `type=hidden` 写 value 会同时改掉 defaultValue，用户改动就永远判不出来。
pub(in crate::sdui::fields) fn carrier(
    prepared: &PreparedField<'_>,
    value: &str,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_form_widgets(sink);
    let attrs = without_attrs(&prepared.control_attributes(), &VISIBLE_ONLY)
        .id(format!("{}-value", prepared.name))
        .attr("type", "text")
        .name(&prepared.name)
        .attr("value", value)
        .boolean("hidden", true)
        .data("kxed-carrier", "");
    sink.render(view! { <input ..attrs> });
}
