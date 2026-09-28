//! 表格的三个下拉：分组与密度在工具条上，每页条数在分页条上。

use super::super::Frame;
use super::{labelled_select, wired_select};
use crate::table::query::TableDensity;
use crate::table::url::KEY_PER_PAGE;
use crate::{Html, HtmlOption, ToHtml};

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
    Some(labelled_select(&label, control))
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
    Some(labelled_select(&label, control))
}

/// 每页条数是分页器的一部分（Ant Pagination 的 sizeChanger），由分页条放在页码之后。
pub(in crate::table::render) fn per_page_select(frame: &Frame<'_>) -> Option<Html> {
    let options = &frame.table.toolbar.per_page_options;
    if options.is_empty() {
        return None;
    }
    let current = frame.state.query().per_page();
    let label = frame.table.toolbar.per_page_label.get(&frame.ctx);
    let mut control = wired_select(frame.state.field_target(KEY_PER_PAGE), &label);
    for option in options {
        let text = option.to_string();
        let mut element = HtmlOption::new().value(&text);
        if *option == current {
            element = element.selected();
        }
        control = control.child(element.child(Html::text(&text)));
    }
    Some(labelled_select(&label, control))
}
