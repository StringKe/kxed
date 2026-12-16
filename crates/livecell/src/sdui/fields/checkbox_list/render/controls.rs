use crate::sdui::fields::choice::OptionText;
use crate::sdui::schema::{prepared::PreparedField, ChoiceControlKind, ElementKind, Size, Variant};
use crate::sdui::{view, AttrBag, AttrBagExt, RenderSink};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_option(
    prepared: &PreparedField<'_>,
    id: &str,
    value: &str,
    label: &str,
    description: Option<&str>,
    checked: bool,
    disabled: bool,
    searchable: bool,
    group_heading: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let mut input_attrs = prepared
        .choice_control_attributes(ChoiceControlKind::Checkbox)
        .data("livecell-value", "array")
        .id(id)
        .attr("type", "checkbox")
        .name(&prepared.name)
        .class(ElementKind::CHECKBOX.default_classes())
        .attr("value", value);
    if checked {
        input_attrs = input_attrs.boolean("checked", true);
    }
    if disabled {
        input_attrs = input_attrs.boolean("disabled", true);
    }
    let text = OptionText::plain(label).describe(description);
    let mut item_attrs = AttrBag::new()
        .attr("for", id)
        .data("livecell-key", format!("option:{}:{value}", prepared.name));
    if text.is_stacked() {
        item_attrs = item_attrs.class(ElementKind::OPTION_STACKED.default_classes());
    }
    if searchable {
        let hay = match (group_heading, description) {
            (Some(g), Some(d)) => format!("{g} {label} {value} {d}"),
            (Some(g), None) => format!("{g} {label} {value}"),
            (None, _) => label.to_owned(),
        };
        item_attrs = item_attrs.attr("x-show", show_expression(&hay));
    }
    sink.render(view! {
        <label ..item_attrs>
            <input ..input_attrs>
            {text.view()}
        </label>
    });
}

pub(super) fn render_bulk_toggle_button(
    field_name: &str,
    group_values: &[String],
    selected: &[String],
    select_all_label: &str,
    deselect_all_label: &str,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_sdui_components(sink);
    let all_selected = !group_values.is_empty()
        && group_values
            .iter()
            .all(|item| selected.iter().any(|cur| cur == item));
    let initial_label = if all_selected {
        deselect_all_label
    } else {
        select_all_label
    };
    let options = serde_json::json!({
        "field": field_name,
        "values": group_values,
        "selectAllLabel": select_all_label,
        "deselectAllLabel": deselect_all_label,
    });
    let x_data = format!("kxedCheckboxBulk({options})");
    let attrs = Size::Xs
        .apply(AttrBag::new())
        .class(ElementKind::BUTTON.default_classes())
        .class(Variant::Subtle.class())
        .class("kxed-checkbox-bulk-toggle");
    sink.render(view! {
        <button
            ..attrs
            type="button"
            data-kxed-bulk-toggle=field_name
            x-data=x_data.as_str()
            x-on:click="toggle()"
            x-text="label()"
        >
            {initial_label}
        </button>
    });
}

/// 本地过滤：搜索词为空时全部显示，否则按标签做大小写无关的子串匹配。
pub(super) fn show_expression(label: &str) -> String {
    let label = serde_json::to_string(label).expect("checkbox option label serializes");
    format!("search === '' || {label}.toLowerCase().includes(search.toLowerCase())")
}
