use super::super::RowPlan;
use super::Row;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink};
use serde_json::{json, Value};

/// 表头与行共用同一套列，因此第三格必须存在，否则动作列会把值列挤到表头之外。
pub(super) fn render_headings(key: &str, value: &str, sink: &mut RenderSink<'_>) {
    let head_class = ElementKind::KEY_VALUE_HEAD.default_classes();
    sink.render(view! {
        <div class=head_class>
            {Lazy::new(|s: &mut RenderSink<'_>| {
                render_heading(key, s);
                render_heading(value, s);
                render_heading("", s);
            })}
        </div>
    });
}

fn render_heading(text: &str, sink: &mut RenderSink<'_>) {
    let class = ElementKind::KEY_VALUE_HEADING.default_classes();
    if text.is_empty() {
        sink.render(view! { <span class=class aria-hidden="true"></span> });
    } else {
        sink.render(view! { <span class=class>{text}</span> });
    }
}

pub(super) fn render_step(
    action: &str,
    label: &str,
    name: &str,
    row: &Row<'_>,
    direction: i8,
    sink: &mut RenderSink<'_>,
) {
    let params = if action.starts_with("$field.") {
        row.located(name, Some(json!(direction)))
    } else {
        json!([row.index, row.entry.0, direction])
    };
    let class = ElementKind::KEY_VALUE_REORDER.default_classes();
    let encoded = encode(&params);
    sink.render(view! {
        <button
            class=class
            type="button"
            aria-label=label
            data-livecell-click=action
            data-livecell-params=encoded.as_str()
        >
            {label}
        </button>
    });
}

pub(super) fn render_delete_button(
    action: &str,
    name: &str,
    row: &Row<'_>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let params = if action.starts_with("$field.") {
        row.located(name, None)
    } else {
        json!([row.index, row.entry.0])
    };
    let class = ElementKind::KEY_VALUE_DELETE.default_classes();
    let aria_label = ctx.sdui("sdui-key-value-remove");
    let encoded = encode(&params);
    let label = ctx.sdui("sdui-remove");
    sink.render(view! {
        <button
            class=class
            type="button"
            aria-label=aria_label.as_str()
            data-livecell-click=action
            data-livecell-params=encoded.as_str()
        >
            {label.as_str()}
        </button>
    });
}

pub(super) fn encode(params: &Value) -> String {
    serde_json::to_string(params).expect("key value params serialize")
}

pub(super) fn render_key_control(
    attrs: AttrBag,
    name: &str,
    index: usize,
    key: &str,
    plan: &RowPlan,
    sink: &mut RenderSink<'_>,
) {
    if let Some(options) = &plan.key_options {
        if plan.editable_keys && plan.interactive {
            let select_attrs = attrs
                .name(format!("{name}[{index}][key]"))
                .aria("label", &plan.key_aria_label);
            let show_placeholder = !plan.key_placeholder.is_empty();
            let placeholder_selected = key.is_empty();
            let placeholder_text = plan.key_placeholder.as_str();
            let matched = key.is_empty() || options.iter().any(|(opt_val, _, _)| opt_val == key);
            // 原生 select 画不了内联图标，箭头作为兄弟节点叠在包裹层右侧，与自绘下拉同一个 chevron。
            sink.render(view! {
                <span class="kxed-native-select">
                <select ..select_attrs>
                    @if show_placeholder {
                        <option value="" selected=placeholder_selected>{placeholder_text}</option>
                    }
                    @for (opt_idx, (opt_val, opt_label, disabled)) in options.iter().enumerate() key=opt_idx {
                        <option
                            value=opt_val.as_str()
                            disabled=*disabled
                            selected={opt_val == key}
                        >
                            {opt_label.as_str()}
                        </option>
                    }
                    @if !matched {
                        <option value=key selected=true>{key}</option>
                    }
                </select>
                {Lazy::new(crate::sdui::fields::render_combobox_chevron)}
                </span>
            });
            return;
        }
    }
    let mut input_attrs = attrs
        .attr("type", "text")
        .name(format!("{name}[{index}][key]"))
        .attr("value", key)
        .aria("label", &plan.key_aria_label)
        .attr("placeholder", &plan.key_placeholder);
    if !plan.editable_keys {
        input_attrs = input_attrs.boolean("readonly", true);
    }
    sink.render(view! { <input ..input_attrs> });
}
