//! 一条根记录连同它的展开区与已展开的子行。子行紧跟父行输出，同处一个 `<tbody>`，分页只按根行计数；展开区是跨满整行的一行，内容由 `Table::expandable` 的同步闭包渲染。

use super::{row, Frame};
use crate::sdui::schema::ElementKind;
use crate::sdui::table::component::ExpandedRow;
use crate::sdui::table::records::Record;
use crate::sdui::{Html, HtmlTd, HtmlTr, ToHtml};
use serde_json::Value;

/// 树的最大渲染深度。数据源返回的树没有深度约束，这里截断以免递归失控。
const MAX_DEPTH: usize = 32;

pub(super) fn render(frame: &Frame<'_>, record: &Record, index: usize) -> Vec<Html> {
    let mut rows = Vec::new();
    push(frame, record, Some(index), 0, &mut rows);
    rows
}

fn push(
    frame: &Frame<'_>,
    record: &Record,
    index: Option<usize>,
    depth: usize,
    rows: &mut Vec<Html>,
) {
    rows.push(row::render(frame, record, index, depth));
    if frame.state.is_detail_open(record.key()) {
        if let Some(detail) = detail_row(frame, record) {
            rows.push(detail);
        }
    }
    if depth >= MAX_DEPTH || !frame.state.is_expanded(record.key()) {
        return;
    }
    for child in record.children().unwrap_or_default() {
        push(frame, child, None, depth + 1, rows);
    }
}

fn detail_row(frame: &Frame<'_>, record: &Record) -> Option<Html> {
    let render = frame.table.view.expand.as_ref()?;
    let ctx = frame.ctx.for_record(record.value());
    let missing = Value::Null;
    let detail = frame.state.detail(record.key()).unwrap_or(&missing);
    let content = render(&ExpandedRow {
        ctx,
        record,
        detail,
    });
    Some(
        HtmlTr::new()
            .class(ElementKind::TABLE_ROW.default_classes())
            .class(ElementKind::TABLE_EXPANDED_ROW.default_classes())
            .data("livecell-key", format!("detail:{}", record.key()))
            .child(
                HtmlTd::new()
                    .class(ElementKind::TABLE_EXPANDED_CELL.default_classes())
                    .colspan(frame.span())
                    .child(content),
            )
            .to_html(),
    )
}
