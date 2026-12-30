//! 日期一族的输入框：整个输入框是打开浮层的按钮，可见文字是格式化后的值，真实值放在隐藏载体里，不能键入。

use crate::sdui::fields::pin_input::carrier;
use crate::sdui::schema::{ClosureCtx, ElementKind, PreparedField};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, RenderSsr, view};

const DATE_INPUT: ElementKind = ElementKind::new("kxed-date-input");
const DATE_CLEAR: ElementKind = ElementKind::new("kxed-date-range-clear");
pub(super) const DATE_INPUT_TEXT: ElementKind = ElementKind::new("kxed-date-input-text");
pub(super) const DATE_INPUT_PLACEHOLDER: ElementKind =
    ElementKind::new("kxed-date-input-placeholder");

/// 输入框才认的约束属性：按钮上无效，约束与客户端规则留在载体上。
const INPUT_ONLY: [&str; 11] = [
    "required",
    "readonly",
    "placeholder",
    "minlength",
    "maxlength",
    "min",
    "max",
    "step",
    "pattern",
    "inputmode",
    "autocomplete",
];

/// 载体不可见也不可聚焦，展示与可访问属性都留给按钮；input/change 只在载体上触发，字段的这两个事件监听跟着载体走。
const CARRIER_DROP: [&str; 18] = [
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
    "pattern",
    "data-livecell-on-click",
    "data-livecell-on-dblclick",
    "data-livecell-on-focus",
    "data-livecell-on-blur",
    "data-livecell-on-keydown",
    "data-livecell-on-keyup",
];

/// 触发按钮的公共属性。`interactive` 为假时不接点击：Enter 与 Space 由原生按钮转成同一次点击。
pub(crate) fn trigger_base(attrs: AttrBag, panel_id: &str, interactive: bool) -> AttrBag {
    let attrs = attrs
        .attr("type", "button")
        .class(DATE_INPUT.default_classes())
        .aria("haspopup", "dialog")
        .aria("controls", panel_id);
    if !interactive {
        return attrs;
    }
    attrs
        .attr("x-bind:aria-expanded", "open")
        .attr("x-on:click", "toggle()")
}

/// 字段的触发按钮：禁用由字段外壳的 `disabled` 呈现，只读不换外观、只换默认光标。
pub(super) fn trigger_attributes(
    prepared: &PreparedField<'_>,
    ctx: &ClosureCtx<'_>,
    panel_id: &str,
    interactive: bool,
) -> AttrBag {
    let visible = carrier::visible_attributes(prepared);
    let attrs = carrier::without_attrs(&visible, &INPUT_ONLY);
    let attrs = carrier::without_attrs(
        &attrs,
        &["data-livecell-on-input", "data-livecell-on-change"],
    )
    .id(&prepared.name);
    let mut attrs = named_by_value(prepared, attrs);
    if !interactive && prepared.field().is_readonly(ctx) && !prepared.field().is_disabled(ctx) {
        attrs = attrs.data("kxed-readonly", "true");
    }
    trigger_base(attrs, panel_id, interactive)
}

/// 按钮里值文字的元素 id。
pub(super) fn text_id(prepared: &PreparedField<'_>) -> String {
    format!("{}-text", prepared.name)
}

/// 名称是字段名接当前值：只靠 `<label for>` 时按钮里的文字读不出来。没有 label 元素时引用按钮自己，取它的 `aria-label`。
fn named_by_value(prepared: &PreparedField<'_>, attrs: AttrBag) -> AttrBag {
    let attrs = prepared.labelled(attrs);
    let label = attrs
        .entries()
        .iter()
        .find(|(name, _)| *name == "aria-labelledby")
        .and_then(|(_, value)| value.as_ref())
        .map_or_else(|| prepared.name.clone(), ToString::to_string);
    attrs.aria("labelledby", format!("{label} {}", text_id(prepared)))
}

pub(crate) fn render_trigger(
    attrs: &AttrBag,
    content: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    sink.render(view! {
        <button ..attrs>
            {crate::sdui::Lazy::new(|s| content(s))}
        </button>
    });
}

/// 紧跟触发按钮的清空键，点击以 `$field.select` 把 `target` 写成空串；`shown` 是清空后本地先显示的文字。
pub(super) fn clear_button(
    prepared: &PreparedField<'_>,
    ctx: &ClosureCtx<'_>,
    target: &str,
    label: String,
    shown: &str,
    marker: &'static str,
) -> impl RenderSsr {
    let extra = AttrBag::new()
        .class(DATE_CLEAR.default_classes())
        .data(marker, "")
        .data("livecell-click", crate::sdui::FIELD_SELECT)
        .data(
            "livecell-params",
            serde_json::json!([target, ""]).to_string(),
        )
        .data("livecell-label", shown);
    crate::sdui::close_button(
        label,
        prepared.field().size.get(ctx),
        crate::sdui::CloseVariant::Transparent,
        extra,
    )
}

/// 单值的可见文字；`label_path` 给出时乐观写值会直接换掉这段文字。
pub(super) fn render_text(
    id: &str,
    text: &str,
    placeholder: &str,
    label_path: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = AttrBag::new()
        .id(id)
        .class(DATE_INPUT_TEXT.default_classes())
        .data("kxed-date-text", "")
        .data("kxed-placeholder", placeholder);
    if let Some(path) = label_path {
        attrs = attrs.data("livecell-selected-label", path);
    }
    sink.render(view! {
        <span ..attrs>
            @if text.is_empty() {
                <span class={DATE_INPUT_PLACEHOLDER.default_classes()}>{placeholder}</span>
            } else {
                {text}
            }
        </span>
    });
}

/// 载体是带 `hidden` 的 text input，理由同 `carrier::carrier`：表单态恢复按 value 与 defaultValue 判脏。
pub(super) fn render_carrier(prepared: &PreparedField<'_>, value: &str, sink: &mut RenderSink<'_>) {
    let attrs = carrier::without_attrs(&prepared.control_attributes(), &CARRIER_DROP)
        .id(format!("{}-value", prepared.name))
        .attr("type", "text")
        .name(&prepared.name)
        .attr("value", value)
        .boolean("hidden", true)
        .data("kxed-carrier", "");
    sink.render(view! { <input ..attrs> });
}

/// 同一组格子里唯一的 Tab 停靠点：已选、今天、第一个可用，依次取第一个可用的。
pub(super) fn tab_stop<T: PartialEq + Copy>(
    cells: impl IntoIterator<Item = (T, bool)>,
    selected: Option<T>,
    today: Option<T>,
) -> Option<T> {
    let enabled: Vec<T> = cells
        .into_iter()
        .filter_map(|(cell, blocked)| (!blocked).then_some(cell))
        .collect();
    [selected, today]
        .into_iter()
        .flatten()
        .find(|wanted| enabled.contains(wanted))
        .or_else(|| enabled.first().copied())
}

pub(super) fn tabindex(attrs: AttrBag, stop: bool) -> AttrBag {
    attrs.tabindex(if stop { 0 } else { -1 })
}
