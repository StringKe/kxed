//! 一条根记录连同它的展开区与已展开的子行。子行紧跟父行输出，同处一个 `<tbody>`，分页只按根行计数；展开区是跨满整行的一行，内容由 `Table::expandable` 的同步闭包渲染。

use super::{Frame, row};
use crate::sdui::schema::ElementKind;
use crate::sdui::table::component::ExpandedRow;
use crate::sdui::table::records::Record;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};
use serde_json::Value;

/// 树的最大渲染深度。数据源返回的树没有深度约束，这里截断以免递归失控。
const MAX_DEPTH: usize = 32;

pub(super) fn render(frame: &Frame<'_>, record: &Record, index: usize, sink: &mut RenderSink<'_>) {
    push(
        frame,
        record,
        Some(index),
        0,
        root_position(frame, index),
        sink,
    );
}

/// 根行在全部根记录里的 `aria-posinset` 与 `aria-setsize`；总数未知时按 ARIA 写 -1。
fn root_position(frame: &Frame<'_>, index: usize) -> (u64, Option<u64>) {
    let query = frame.state.query();
    let local = index as u64 + 1;
    match frame.state.snapshot().total() {
        Some(total) => {
            let before = u64::from(query.page().saturating_sub(1)) * u64::from(query.per_page());
            (before + local, Some(total.max(before + local)))
        }
        None => (local, None),
    }
}

fn push(
    frame: &Frame<'_>,
    record: &Record,
    index: Option<usize>,
    depth: usize,
    position: (u64, Option<u64>),
    sink: &mut RenderSink<'_>,
) {
    let expanded = frame.tree && record.has_children() && frame.state.is_record_expanded(record);
    row::render(frame, record, index, depth, position, expanded, sink);
    if frame.state.is_detail_open(record.key()) {
        detail_row(frame, record, sink);
    }
    if depth >= MAX_DEPTH || !expanded {
        return;
    }
    let children = record.children().unwrap_or_default();
    let size = Some(children.len() as u64);
    for (position, child) in (1..).zip(children) {
        push(frame, child, None, depth + 1, (position, size), sink);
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
    let cell_class = ElementKind::TABLE_EXPANDED_CELL.default_classes();
    let colspan = frame.span().to_string();
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        render(
            &ExpandedRow {
                ctx,
                record,
                detail,
            },
            s,
        );
    });
    sink.render(crate::view! {
        <tr ..&tr_attrs>
            <td class={cell_class} colspan={&colspan}>{&body}</td>
        </tr>
    });
}
