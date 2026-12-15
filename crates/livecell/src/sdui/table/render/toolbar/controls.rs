//! 表格的三个下拉：分组与密度在工具条上，每页条数在分页条上。

use super::super::pagination::SIZE;
use super::super::Frame;
use super::{labelled_select, wired_select};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::pagination::markup;
use crate::sdui::schema::Color;
use crate::sdui::table::query::TableDensity;
use crate::sdui::table::url::KEY_PER_PAGE;
use crate::sdui::{Button, RenderSink};

/// 工具条一键刷新按钮，点击走与错误态重试相同的 `$table.<表>.$reload`。
pub(super) fn refresh_button(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    if !frame.table.toolbar.refreshable {
        return;
    }
    let label = frame.table.toolbar.refresh_label.get(&frame.ctx);
    Button::make(label)
        .color(Color::Default)
        .outlined()
        .icon(crate::sdui::icons::refresh())
        .action(frame.state.reload_action())
        .render_with_context(&frame.ctx, sink);
}

/// 密度下拉。它是视图偏好，事件返回 `Unchanged`，产品按 `matches_location` 决定是否写回 URL。
pub(super) fn density_select(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let view = &frame.table.view;
    if !view.density_select {
        return;
    }
    let current = frame.density();
    let label = view.density_label.get(&frame.ctx);
    let options = TableDensity::ALL
        .iter()
        .zip(&view.density_labels)
        .map(|(density, text)| SimpleOption::new(density.as_str(), text.get(&frame.ctx)));
    let control =
        wired_select(frame.state.density_target(), &label, current.as_str()).options(options);
    labelled_select(frame, &label, |s| control.render(s), sink);
}

pub(super) fn group_select(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let groups = &frame.table.toolbar.groups;
    if groups.is_empty() {
        return;
    }
    let current = frame
        .state
        .query()
        .group()
        .map_or("", |group| group.column());
    let label = frame.table.toolbar.group_label.get(&frame.ctx);
    let mut options = vec![SimpleOption::new(
        "",
        frame.table.toolbar.group_none_label.get(&frame.ctx),
    )];
    for (column, text) in groups {
        options.push(SimpleOption::new(column, text.get(&frame.ctx)));
    }
    let control = wired_select(frame.state.group_target(), &label, current).options(options);
    labelled_select(frame, &label, |s| control.render(s), sink);
}

/// 每页条数是分页器的一部分，由分页条放在页码之后，与独立 `Pagination` 的条数下拉同一 DOM。
pub(in crate::sdui::table::render) fn per_page_select(
    frame: &Frame<'_>,
    sink: &mut RenderSink<'_>,
) {
    let options = &frame.table.toolbar.per_page_options;
    if options.is_empty() {
        return;
    }
    let current = frame.state.query().per_page();
    let label = frame.table.toolbar.per_page_label.get(&frame.ctx);
    let unit = frame.ctx.sdui("sdui-pagination-per-page-unit");
    let choices = options.iter().map(|option| {
        let value = option.to_string();
        SimpleOption::new(value.clone(), format!("{value} {unit}"))
    });
    let control = SimpleSelect::new(label, current.to_string())
        .model(frame.state.field_target(KEY_PER_PAGE))
        .options(choices);
    markup::render_size_select(control, SIZE, sink);
}
