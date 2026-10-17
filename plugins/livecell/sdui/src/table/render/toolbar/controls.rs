//! 表格的三个下拉：分组与密度在工具条上，每页条数在分页条上。

use super::super::pagination::SIZE;
use super::super::Frame;
use super::{labelled_select, wired_select};
use crate::pagination::markup;
use crate::table::query::TableDensity;
use crate::table::url::KEY_PER_PAGE;
use crate::{Html, HtmlOption, HtmlSelect, ToHtml};

/// 密度下拉。它是视图偏好，事件返回 `Unchanged`，产品按 `location_matches` 决定是否写回 URL。
pub(super) fn density_select(frame: &Frame<'_>) -> Option<Html> {
    let view = &frame.table.view;
    if !view.density_select {
        return None;
    }
    let current = frame.density();
    let label = view.density_label.get(&frame.ctx);
    let mut control = wired_select(frame.state.density_target(), &label);
    for (density, text) in TableDensity::ALL.iter().zip(&view.density_labels) {
        let mut option = HtmlOption::new().value(density.as_str());
        if *density == current {
            option = option.selected();
        }
        control = control.child(option.child(Html::text(&text.get(&frame.ctx))));
    }
    Some(labelled_select(frame, &label, control))
}

pub(super) fn group_select(frame: &Frame<'_>) -> Option<Html> {
    let groups = &frame.table.toolbar.groups;
    if groups.is_empty() {
        return None;
    }
    let current = frame.state.query().group().map(|group| group.column());
    let label = frame.table.toolbar.group_label.get(&frame.ctx);
    let mut control = wired_select(frame.state.group_target(), &label).child(
        HtmlOption::new()
            .value("")
            .child(Html::text(
                &frame.table.toolbar.group_none_label.get(&frame.ctx),
            ))
            .to_html(),
    );
    for (column, text) in groups {
        let mut option = HtmlOption::new().value(column);
        if current == Some(column.as_str()) {
            option = option.selected();
        }
        control = control.child(option.child(Html::text(&text.get(&frame.ctx))));
    }
    Some(labelled_select(frame, &label, control))
}

/// 每页条数是分页器的一部分（Ant Pagination 的 sizeChanger），由分页条放在页码之后，
/// 与独立 `Pagination` 的条数下拉同一 DOM。
pub(in crate::table::render) fn per_page_select(frame: &Frame<'_>) -> Option<Html> {
    let options = &frame.table.toolbar.per_page_options;
    if options.is_empty() {
        return None;
    }
    let current = frame.state.query().per_page();
    let label = frame.table.toolbar.per_page_label.get(&frame.ctx);
    let unit = frame.ctx.sdui("sdui-pagination-per-page-unit");
    let mut control = HtmlSelect::new()
        .aria("label", &label)
        .data("livecell-model", frame.state.field_target(KEY_PER_PAGE))
        .data("livecell-events", "change")
        .data("livecell-debounce", "0");
    for option in options {
        let value = option.to_string();
        let mut element = HtmlOption::new().value(&value);
        if *option == current {
            element = element.selected();
        }
        control = control.child(element.child(Html::text(&format!("{value} {unit}"))));
    }
    Some(markup::size_select(control, SIZE))
}
