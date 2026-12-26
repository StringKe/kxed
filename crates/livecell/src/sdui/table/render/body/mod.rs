//! 表体：数据行、树形子行、展开区、分组标题行、组汇总行，以及加载、空、错误与无权限四种状态。
//! 每行带稳定的 `data-livecell-key`，morph 因此按记录身份复用 DOM，而不是按位置把第 2 行的输入焦点搬到第 3 行。

mod group;
mod row;
mod tree;

use super::{Frame, empty, summary};
use crate::sdui::RenderSink;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::state::LoadStatus;

pub(in crate::sdui::table::render) fn render(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let class = ElementKind::TABLE_BODY.default_classes();
    let body_key = format!("table-body:{}", frame.state.columns_path());
    let body = crate::Lazy::new(|s| render_rows(frame, s));
    sink.render(crate::view! {
        <tbody class={class} data-livecell-key={&body_key}>{&body}</tbody>
    });
}

fn render_rows(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let records = frame.state.records();
    match frame.state.status() {
        LoadStatus::Failed(error) if error.is_forbidden() => {
            let message = error.localized_message(&frame.ctx);
            empty::forbidden(frame, &message, sink);
            return;
        }
        LoadStatus::Failed(error) => {
            let message = error.localized_message_with_filter_label(&frame.ctx, |key| {
                frame.table.filter_label_for_key(key, &frame.ctx)
            });
            empty::error(frame, &message, error.is_retryable(), sink);
            if records.is_empty() {
                return;
            }
        }
        LoadStatus::Idle | LoadStatus::Loading if records.is_empty() => {
            empty::skeleton(frame, sink);
            return;
        }
        _ if records.is_empty() => {
            empty::render(frame, sink);
            return;
        }
        _ => {}
    }
    sink.without_anchors(|rows| render_records(frame, rows));
}

fn render_records(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let records = frame.state.records();
    let groups = frame.state.snapshot().groups();
    if groups.is_empty() {
        for (index, record) in records.iter().enumerate() {
            tree::render(frame, record, index, sink);
        }
        return;
    }
    let mut cursor = 0usize;
    for boundary in groups {
        let start = boundary.start().min(records.len()).max(cursor);
        let end = boundary.end().min(records.len());
        if start >= end {
            continue;
        }
        // 组边界之外的记录照常渲染：数据源可以只对一部分记录分组，落在组外的行不该因此消失。
        for (index, record) in records.iter().enumerate().take(start).skip(cursor) {
            tree::render(frame, record, index, sink);
        }
        group::header(frame, boundary, sink);
        for (index, record) in records.iter().enumerate().take(end).skip(start) {
            tree::render(frame, record, index, sink);
        }
        if boundary.has_summaries() && frame.has_summary() {
            summary::row(frame, &boundary.summaries_value(), sink);
        }
        cursor = end;
    }
    for (index, record) in records.iter().enumerate().skip(cursor) {
        tree::render(frame, record, index, sink);
    }
}
