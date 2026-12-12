//! 一条根记录连同它的展开区与已展开的子行。子行紧跟父行输出，同处一个 `<tbody>`，分页只按根行计数；展开区是跨满整行的一行，内容由 `Table::expandable` 的同步闭包渲染。

use super::{row, Frame};
use crate::sdui::schema::ElementKind;
use crate::sdui::table::component::ExpandedRow;
use crate::sdui::table::records::Record;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};
use serde_json::Value;

/// 树的最大渲染深度。数据源返回的树没有深度约束，这里截断以免递归失控。
const MAX_DEPTH: usize = 32;

pub(super) fn render(
    frame: &Frame<'_>,
    record: &Record,
    index: usize,
    sink: &mut RenderSink<'_>,
) {
    push(frame, record, Some(index), 0, sink);
}

fn push(
    frame: &Frame<'_>,
    record: &Record,
    index: Option<usize>,
    depth: usize,
    sink: &mut RenderSink<'_>,
) {
    row::render(frame, record, index, depth, sink);
    if frame.state.is_detail_open(record.key()) {
        detail_row(frame, record, sink);
    }
    if depth >= MAX_DEPTH || !frame.state.is_expanded(record.key()) {
        return;
    }
    for child in record.children().unwrap_or_default() {
        push(frame, child, None, depth + 1, sink);
    }
}

fn detail_row(frame: &Frame<'_>, record: &Record, sink: &mut RenderSink<'_>) {
    let Some(render) = frame.table.view.expand.as_ref() else {
        return;
    };
    let ctx = frame.ctx.for_record(record.value());
    let missing = Value::Null;
    let detail = frame.state.detail(record.key()).unwrap_or(&missing);
    let tr_attrs = AttrBag::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .class(ElementKind::TABLE_EXPANDED_ROW.default_classes())
        .data("livecell-key", format!("detail:{}", record.key()));
    sink.buf.push_static("<tr");
    tr_attrs.write_to(sink.buf);
    sink.buf.push_static("><td class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TABLE_EXPANDED_CELL.default_classes());
    sink.buf.push_static("\" colspan=\"");
    sink.buf.push_u64(u64::from(frame.span()));
    sink.buf.push_static("\">");
    render(
        &ExpandedRow {
            ctx,
            record,
            detail,
        },
        sink,
    );
    sink.buf.push_static("</td></tr>");
}
