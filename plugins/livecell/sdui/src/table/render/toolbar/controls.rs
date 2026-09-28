//! 工具条上的三个下拉与一组批量动作：分组、每页条数与密度。

use super::super::Frame;
use super::{labelled_select, wired_select};
use crate::schema::{ElementKind, SchemaSource};
use crate::table::query::TableDensity;
use crate::table::url::KEY_PER_PAGE;
use crate::{Html, HtmlDiv, HtmlOption, ToHtml};
use serde_json::json;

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

pub(super) fn per_page_select(frame: &Frame<'_>) -> Option<Html> {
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

/// 批量动作的求值根是一条合成记录 `{"selected": [...], "count": n}`，
/// 按钮因此能用普通闭包把当前选中的 key 写进自己的参数。
pub(super) fn bulk_actions(frame: &Frame<'_>, source: &SchemaSource) -> Html {
    let selection = json!({"selected": frame.selected, "count": frame.selected.len()});
    let ctx = frame.ctx.for_record(&selection);
    HtmlDiv::new()
        .class(ElementKind::TABLE_ROW_ACTIONS.default_classes())
        .child(source.get(&ctx).render(&ctx))
        .to_html()
}
