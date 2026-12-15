//! 已生效筛选胶囊条：同时汇总普通筛选器与高级条件，提供单项导航清除与一键清空。

use super::{filter_advanced_style, FilterArea};
use crate::sdui::icons;
use crate::sdui::table::filter::bar::FilterFieldKind;
use crate::sdui::table::query::FilterCondition;
use crate::sdui::value::cell_text;
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink};
use serde_json::Value;

struct Chip {
    label: String,
    value: String,
    clear_url: String,
    clear_aria: String,
}

/// 渲染已生效筛选胶囊条。`always_when_active` 为假时（如 `Query` 排布）仅在存在折叠激活项、高级条件或显式构建器时展示，保持旧版查询表单精简。
pub(crate) fn render(
    area: &FilterArea<'_>,
    always_when_active: bool,
    sink: &mut RenderSink<'_>,
) -> bool {
    if !area.active_chips {
        return false;
    }
    let clear_word = area.text(&area.texts.clear);
    let explicit_advanced = area.has_explicit_advanced();
    let mut has_folded_active = false;
    let mut chips = Vec::new();
    if let Some(search) = &area.search {
        let term = area.state.query().search().trim();
        if !term.is_empty() {
            chips.push(Chip {
                clear_aria: format!("{clear_word} {}", search.label),
                label: search.label.clone(),
                value: term.to_owned(),
                clear_url: area.state.clear_search_url(),
            });
        }
    }
    for (index, filter) in area.filters.iter().enumerate() {
        let prepared = area.prepared(&**filter);
        let entries = filter.active_chips(&prepared);
        if entries.is_empty() {
            continue;
        }
        let folded = if explicit_advanced {
            filter.is_advanced()
        } else {
            index >= area.visible
        };
        has_folded_active |= folded;
        for (label, value, clear_url) in entries {
            chips.push(Chip {
                clear_aria: format!("{clear_word} {label}"),
                label,
                value,
                clear_url,
            });
        }
    }
    let conditions = area.state.query().conditions();
    for (index, cond) in conditions.iter().enumerate() {
        let label = area
            .builder
            .and_then(|b| b.find_field(&cond.field))
            .map_or_else(|| cond.field.clone(), |f| f.field_label(&area.ctx));
        let value = format_condition_summary(area, cond);
        chips.push(Chip {
            clear_aria: format!("{clear_word} {label}"),
            label,
            value,
            clear_url: area.state.clear_condition_url(index),
        });
    }
    if chips.is_empty() {
        return false;
    }
    if !always_when_active && conditions.is_empty() && !has_folded_active && area.builder.is_none()
    {
        return false;
    }
    push_style(sink, filter_advanced_style());
    let region_label = area.text(&area.texts.label);
    let clear_all_label = area.text(&area.texts.clear_all);
    let clear_all_url = area.state.clear_all_filters_url();
    let close_icon = icons::x();
    let close_ref = &close_icon;
    sink.render(crate::view! {
        <div class="kxed-filter-chips" role="region" aria-label={&region_label}>
            @for (idx, chip) in chips.iter().enumerate() key=idx {
                {render_chip(chip, close_ref)}
            }
            <a class="kxed-filter-chips-clear" href={&clear_all_url} data-livecell-navigate="">
                {&clear_all_label}
            </a>
        </div>
    });
    true
}

fn render_chip<'a>(
    chip: &'a Chip,
    close_icon: &'a crate::PreEscaped<String>,
) -> impl crate::View + 'a {
    let clear_attrs = AttrBag::new()
        .class("kxed-filter-chip-clear")
        .attr("href", &chip.clear_url)
        .data("livecell-navigate", "")
        .aria("label", &chip.clear_aria);
    crate::view! {
        <span class="kxed-filter-chip">
            <span class="kxed-filter-chip-label">{&chip.label}</span>
            <span class="kxed-filter-chip-value">{&chip.value}</span>
            <a ..&clear_attrs>{close_icon}</a>
        </span>
    }
}

fn format_condition_summary(area: &FilterArea<'_>, cond: &FilterCondition) -> String {
    let op_label = area.ctx.sdui(cond.op.i18n_key());
    if !cond.op.requires_value() {
        return op_label;
    }
    if cond.op.requires_range() {
        let from = cell_text(cond.value.as_ref());
        let to = cell_text(cond.value_to.as_ref());
        return match (from.trim().is_empty(), to.trim().is_empty()) {
            (false, false) => format!("{op_label} {} ~ {}", from.trim(), to.trim()),
            (false, true) => format!(">= {}", from.trim()),
            (true, false) => format!("<= {}", to.trim()),
            (true, true) => op_label,
        };
    }
    let val_text = format_condition_value(area, cond);
    if val_text.is_empty() {
        op_label
    } else {
        format!("{op_label} {val_text}")
    }
}

fn format_condition_value(area: &FilterArea<'_>, cond: &FilterCondition) -> String {
    let Some(field) = area.builder.and_then(|b| b.find_field(&cond.field)) else {
        return cell_text(cond.value.as_ref());
    };
    match field.kind() {
        FilterFieldKind::Boolean => match crate::sdui::value::boolean_state(cond.value.as_ref()) {
            Some(true) => field.boolean_labels(&area.ctx).0,
            Some(false) => field.boolean_labels(&area.ctx).1,
            None => cell_text(cond.value.as_ref()),
        },
        FilterFieldKind::Select => {
            let options = field.resolved_options(&area.ctx);
            let resolve_one = |raw: &str| {
                options
                    .iter()
                    .find(|(v, _)| v == raw)
                    .map_or_else(|| raw.to_owned(), |(_, l)| l.clone())
            };
            match cond.value.as_ref() {
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|item| resolve_one(&cell_text(Some(item))))
                    .collect::<Vec<_>>()
                    .join(", "),
                other => resolve_one(&cell_text(other)),
            }
        }
        _ => cell_text(cond.value.as_ref()),
    }
}
