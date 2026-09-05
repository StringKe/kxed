//! 表体：数据行、分组标题行、组汇总行与空态错误态。每行带稳定的 `data-livewire-key`，
//! morph 因此按记录身份复用 DOM，而不是按位置把第 2 行的输入焦点搬到第 3 行。

mod group;
mod row;

use super::{empty, summary, Frame};
use crate::schema::ElementKind;
use crate::{Html, HtmlTbody, ToHtml};

pub(in crate::table::render) fn render(frame: &Frame<'_>) -> Html {
    let mut body = HtmlTbody::new().class(ElementKind::TABLE_BODY.default_classes());
    if let Some(error) = frame.state.status().error() {
        body = body.child(empty::error(frame, error.message()));
    }
    let records = frame.state.records();
    if records.is_empty() {
        return body.child(empty::render(frame)).to_html();
    }
    let groups = frame.state.snapshot().groups();
    if groups.is_empty() {
        for (index, record) in records.iter().enumerate() {
            body = body.child(row::render(frame, record, index));
        }
        return body.to_html();
    }
    let mut cursor = 0usize;
    for boundary in groups {
        let start = boundary.start().min(records.len()).max(cursor);
        let end = boundary.end().min(records.len());
        if start >= end {
            continue;
        }
        // 组边界之外的记录照常渲染：数据源可以只对一部分记录分组，
        // 落在组外的行不该因此消失。
        for (index, record) in records.iter().enumerate().take(start).skip(cursor) {
            body = body.child(row::render(frame, record, index));
        }
        body = body.child(group::header(frame, boundary));
        for (index, record) in records.iter().enumerate().take(end).skip(start) {
            body = body.child(row::render(frame, record, index));
        }
        if boundary.has_summaries() && frame.has_summary() {
            body = body.child(summary::row(frame, &boundary.summaries_value()));
        }
        cursor = end;
    }
    for (index, record) in records.iter().enumerate().skip(cursor) {
        body = body.child(row::render(frame, record, index));
    }
    body.to_html()
}
