//! 表格的三个下拉：分组与密度在工具条上，每页条数在分页条上。

use super::super::Frame;
use super::super::pagination::SIZE;
use super::{labelled_select, wired_select};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::pagination::markup;
use crate::sdui::table::query::TableDensity;
use crate::sdui::table::url::KEY_PER_PAGE;
use crate::sdui::{Button, RenderSink};

/// 工具条一键刷新按钮，点击走与错误态重试相同的 `$table.<表>.$reload`。
pub(super) fn refresh_button(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    if !frame.table.toolbar.refreshable || super::filters::refresh_in_form(frame) {
        return;
    }
    let label = frame.table.toolbar.refresh_label.get(&frame.ctx);
    Button::make(label)
        .variant_default()
        .icon(crate::sdui::icons::refresh())
        .action(frame.state.reload_action())
        .render_with_context(&frame.ctx, sink);
}

/// 密度下拉：纯本地当帧切换 `data-density` 并经 `history.replaceState` 同步网址查询参数（保留链接分享能力），不发服务端请求。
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
    let param = frame.state.url_key(crate::sdui::table::url::KEY_DENSITY);
    let control = SimpleSelect::new(&label, current.as_str())
        .compact()
        .size(frame.table.toolbar.size)
        .extra_input_attr("data-kxed-density-select", param)
        .extra_input_attr("data-kxed-density-default", view.density.as_str())
        .options(options);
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
    let control = wired_select(frame.state.group_target(), &label, current)
        .size(frame.table.toolbar.size)
        .options(options);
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
