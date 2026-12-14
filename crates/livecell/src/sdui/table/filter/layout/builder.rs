//! 高级条件构造器渲染：逻辑组合切换、字段/运算符/值多行编辑器与底部操作区。

use super::builder_value::write_value_control;
use super::{filter_advanced_style, write_action_button, write_submit_button, FilterArea};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::icons;
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::table::filter::bar::FilterBuilder;
use crate::sdui::table::query::FilterCondition;
use crate::sdui::table::state::{
    FILTER_ADD_CONDITION, FILTER_CLEAR_CONDITIONS, FILTER_REMOVE_CONDITION, FILTER_RESET,
};
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink};

pub(crate) fn render(
    area: &FilterArea<'_>,
    builder: &FilterBuilder,
    include_actions: bool,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_sdui_components(sink);
    push_style(sink, filter_advanced_style());
    let conditions = area.state.effective_conditions();
    let can_add = !builder.is_empty() && conditions.len() < builder.max_conditions();
    let key = format!("filter-builder:{}", area.state.table());
    let match_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if builder.allows_or() {
            write_match_row(area, s);
        }
    });
    let rows_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_rows(area, builder, conditions, s);
    });
    let footer_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_footer(area, can_add, !conditions.is_empty(), include_actions, s);
    });
    sink.render(crate::view! {
        <div class="kxed-filter-builder" data-livecell-key={&key}>
            {&match_view}
            {&rows_view}
            {&footer_view}
        </div>
    });
}

fn write_match_row(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    let all_label = area.text(&area.texts.match_all);
    let any_label = area.text(&area.texts.match_any);
    let selected = area.state.effective_filter_match().as_str();
    let select = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        SimpleSelect::new(&all_label, selected)
            .model(area.state.draft_filter_match_target())
            .compact()
            .options([
                SimpleOption::new("all", &all_label),
                SimpleOption::new("any", &any_label),
            ])
            .render(s);
    });
    sink.render(crate::view! {
        <div class="kxed-filter-builder-match">{&select}</div>
    });
}

fn write_rows(
    area: &FilterArea<'_>,
    builder: &FilterBuilder,
    conditions: &[FilterCondition],
    sink: &mut RenderSink<'_>,
) {
    if conditions.is_empty() {
        let empty = area.text(&area.texts.empty_conditions);
        sink.render(crate::view! {
            <div class="kxed-filter-builder-rows">
                <p class="kxed-filter-builder-empty">{&empty}</p>
            </div>
        });
        return;
    }
    let rows = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        for (index, condition) in conditions.iter().enumerate() {
            write_row(area, builder, index, condition, s);
        }
    });
    sink.render(crate::view! {
        <div class="kxed-filter-builder-rows">{&rows}</div>
    });
}

fn write_row(
    area: &FilterArea<'_>,
    builder: &FilterBuilder,
    index: usize,
    condition: &FilterCondition,
    sink: &mut RenderSink<'_>,
) {
    let field_def = builder
        .find_field(&condition.field)
        .or_else(|| builder.declared_fields().first());
    let field_select = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        let label = area.text(&area.texts.field);
        let options = builder
            .declared_fields()
            .iter()
            .map(|f| SimpleOption::new(f.key(), f.field_label(&area.ctx)));
        SimpleSelect::new(label, &condition.field)
            .model(area.state.draft_condition_field_target(index))
            .compact()
            .options(options)
            .render(s);
    });
    let op_select = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        let label = area.text(&area.texts.operator);
        let ops = field_def.map_or(&[][..], |f| f.allowed_operators());
        let options = ops
            .iter()
            .map(|op| SimpleOption::new(op.as_str(), area.ctx.sdui(op.i18n_key())));
        SimpleSelect::new(label, condition.op.as_str())
            .model(area.state.draft_condition_op_target(index))
            .compact()
            .options(options)
            .render(s);
    });
    let value_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_value_control(area, field_def, index, condition, s);
    });
    let remove_label = area.text(&area.texts.remove_condition);
    let remove_attrs = AttrBag::new()
        .class("kxed-filter-builder-remove")
        .attr("type", "button")
        .aria("label", &remove_label)
        .data("livecell-click", area.state.filters_action())
        .data(
            "livecell-params",
            serde_json::json!([FILTER_REMOVE_CONDITION, index]).to_string(),
        );
    let remove_icon = icons::x();
    sink.render(crate::view! {
        <div class="kxed-filter-builder-row">
            {&field_select}
            {&op_select}
            {&value_view}
            <button ..&remove_attrs>{&remove_icon}</button>
        </div>
    });
}

fn write_footer(
    area: &FilterArea<'_>,
    can_add: bool,
    has_rows: bool,
    include_actions: bool,
    sink: &mut RenderSink<'_>,
) {
    let add_label = area.text(&area.texts.add_condition);
    let mut add_attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class(Variant::Outlined.class().unwrap_or_default())
        .attr("type", "button")
        .data("livecell-click", area.state.filters_action())
        .data(
            "livecell-params",
            serde_json::json!([FILTER_ADD_CONDITION]).to_string(),
        );
    if !can_add {
        add_attrs = add_attrs.bool_attr("disabled", true);
    }
    let plus_icon = icons::plus();
    let clear_label = area.text(&area.texts.clear_conditions);
    let clear_attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .attr("type", "button")
        .data("livecell-click", area.state.filters_action())
        .data(
            "livecell-params",
            serde_json::json!([FILTER_CLEAR_CONDITIONS]).to_string(),
        );
    let actions = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if include_actions {
            write_action_button(area, &area.text(&area.texts.reset), FILTER_RESET, false, s);
            write_submit_button(area, &area.text(&area.texts.submit), s);
        }
    });
    sink.render(crate::view! {
        <div class="kxed-filter-builder-footer">
            <div class="kxed-filter-builder-tools">
                <button ..&add_attrs>{&plus_icon}<span>{&add_label}</span></button>
                @if has_rows {
                    <button ..&clear_attrs>{&clear_label}</button>
                }
            </div>
            @if include_actions {
                <div class="kxed-filter-builder-actions">{&actions}</div>
            }
        </div>
    });
}
