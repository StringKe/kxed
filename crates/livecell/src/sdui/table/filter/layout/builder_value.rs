//! 高级条件构造器每行的值控件：按字段类型与操作符切换文本、数值、区间、日期、布尔或单/多选下拉。

use super::FilterArea;
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::fields::{DatePicker, NumberInput, Select, SelectOption, TextInput};
use crate::sdui::schema::{LiveBinding, Schema};
use crate::sdui::table::filter::bar::{FilterField, FilterFieldKind};
use crate::sdui::table::query::{FilterCondition, FilterOp};
use crate::sdui::table::state::DRAFT_CONDITIONS_PREFIX;
use crate::sdui::value::cell_text;
use crate::sdui::RenderSink;
use serde_json::Value;

pub(super) fn write_value_control(
    area: &FilterArea<'_>,
    field_def: Option<&FilterField>,
    index: usize,
    condition: &FilterCondition,
    sink: &mut RenderSink<'_>,
) {
    if !condition.op.requires_value() {
        sink.render(crate::view! {
            <div class="kxed-filter-builder-value-empty" aria-hidden="true"></div>
        });
        return;
    }
    let val_path = area
        .state
        .field_path(&format!("{DRAFT_CONDITIONS_PREFIX}{index}_val"));
    let to_path = area
        .state
        .field_path(&format!("{DRAFT_CONDITIONS_PREFIX}{index}_to"));
    let kind = field_def.map_or(FilterFieldKind::Text, FilterField::kind);
    if condition.op.requires_range() {
        let from_label = area.text(&area.texts.value);
        let to_label = area.text(&area.texts.value_to);
        let from_text = cell_text(condition.value.as_ref());
        let to_text = cell_text(condition.value_to.as_ref());
        let from_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            write_scalar_input(kind, &val_path, &from_label, None, &from_text, area, s);
        });
        let to_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            write_scalar_input(kind, &to_path, &to_label, None, &to_text, area, s);
        });
        sink.render(crate::view! {
            <div class="kxed-filter-builder-range">
                {&from_view}
                <span class="kxed-number-range-separator" aria-hidden="true">"~"</span>
                {&to_view}
            </div>
        });
        return;
    }
    let label = area.text(&area.texts.value);
    let custom_ph = field_def.and_then(|f| f.field_placeholder(&area.ctx));
    match kind {
        FilterFieldKind::Boolean => {
            let selected = match crate::sdui::value::boolean_state(condition.value.as_ref()) {
                Some(true) => "true",
                Some(false) => "false",
                None => "",
            };
            let (truthy, falsy) = field_def.map_or_else(
                || (area.ctx.sdui("sdui-yes"), area.ctx.sdui("sdui-no")),
                |f| f.boolean_labels(&area.ctx),
            );
            SimpleSelect::new(label, selected)
                .model(area.state.draft_condition_val_target(index))
                .compact()
                .options([
                    SimpleOption::new("", area.ctx.sdui("sdui-all")),
                    SimpleOption::new("true", truthy),
                    SimpleOption::new("false", falsy),
                ])
                .render(sink);
        }
        FilterFieldKind::Select
            if field_def.is_some_and(|f| !f.resolved_options(&area.ctx).is_empty()) =>
        {
            let options = field_def.expect("checked").resolved_options(&area.ctx);
            if matches!(condition.op, FilterOp::In | FilterOp::NotIn) {
                let selected = array_values(condition.value.as_ref());
                let mut select = Select::make(val_path)
                    .label(label)
                    .hidden_label()
                    .multiple()
                    .searchable()
                    .placeholder(custom_ph.unwrap_or_else(|| area.ctx.sdui("sdui-all")))
                    .options(options.into_iter().map(|(v, l)| SelectOption::new(v, l)))
                    .live_with(LiveBinding::new().on_change());
                if !selected.is_empty() {
                    select = select.values(selected);
                }
                Schema::new().component(select).render(&area.ctx, sink);
            } else {
                let selected = cell_text(condition.value.as_ref());
                let mut list = vec![SimpleOption::new("", area.ctx.sdui("sdui-all"))];
                for (value, text) in options {
                    list.push(SimpleOption::new(value, text));
                }
                SimpleSelect::new(label, selected)
                    .model(area.state.draft_condition_val_target(index))
                    .compact()
                    .options(list)
                    .render(sink);
            }
        }
        _ => {
            let placeholder = if matches!(condition.op, FilterOp::In | FilterOp::NotIn) {
                custom_ph.or_else(|| Some(area.ctx.sdui("sdui-filter-values-placeholder")))
            } else {
                custom_ph
            };
            let text = cell_text(condition.value.as_ref());
            let effective_kind = if matches!(condition.op, FilterOp::In | FilterOp::NotIn) {
                FilterFieldKind::Text
            } else {
                kind
            };
            write_scalar_input(
                effective_kind,
                &val_path,
                &label,
                placeholder.as_deref(),
                &text,
                area,
                sink,
            );
        }
    }
}

fn write_scalar_input(
    kind: FilterFieldKind,
    path: &str,
    label: &str,
    placeholder: Option<&str>,
    value: &str,
    area: &FilterArea<'_>,
    sink: &mut RenderSink<'_>,
) {
    let ph = placeholder.unwrap_or(label);
    match kind {
        FilterFieldKind::Number => {
            let field = NumberInput::make(path)
                .label(label)
                .hidden_label()
                .placeholder(ph)
                .value(value);
            Schema::new().component(field).render(&area.ctx, sink);
        }
        FilterFieldKind::Date => {
            let field = DatePicker::make(path)
                .calendar()
                .close_on_date_selection()
                .label(label)
                .hidden_label()
                .placeholder(ph)
                .value(value)
                .live_with(LiveBinding::new().on_change());
            Schema::new().component(field).render(&area.ctx, sink);
        }
        _ => {
            let field = TextInput::make(path)
                .label(label)
                .hidden_label()
                .placeholder(ph)
                .value(value);
            Schema::new().component(field).render(&area.ctx, sink);
        }
    }
}

fn array_values(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| cell_text(Some(item)))
            .filter(|text| !text.is_empty())
            .collect(),
        Some(other) => {
            let text = cell_text(Some(other));
            if text.is_empty() {
                Vec::new()
            } else {
                vec![text]
            }
        }
        None => Vec::new(),
    }
}
