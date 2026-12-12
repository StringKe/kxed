//! 两级表头渲染：当可见列存在 `ColumnGroup` 归属时，拆成组头行与叶列行，自动计算 `colspan` 与 `rowspan="2"` 并兼容固定列与排序列。

use super::fixed::{Sticky, FIXED_END, FIXED_END_EDGE, FIXED_START, FIXED_START_EDGE};
use super::head::{actions_header, header_cell, leading_headers};
use super::Frame;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::column::{ColumnAlign, ColumnFixed};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};

/// 若当前可见列没有任何列属于已声明的 `ColumnGroup`，返回 `false` 走单级表头。
pub(super) fn grouped_rows(frame: &Frame<'_>, sink: &mut RenderSink<'_>) -> bool {
    if frame.table.column_groups.is_empty() {
        return false;
    }
    let memberships: Vec<Option<usize>> = frame
        .columns
        .iter()
        .map(|col| group_of(frame, &col.column().name))
        .collect();
    if memberships.iter().all(Option::is_none) {
        return false;
    }

    let top_attrs = AttrBag::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .data("header-level", "group");
    let top_body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        leading_headers(frame, Some(2), s);

        let mut idx = 0;
        while idx < frame.columns.len() {
            match memberships[idx] {
                None => {
                    header_cell(frame, idx, frame.columns[idx].column(), Some(2), s);
                    idx += 1;
                }
                Some(group_id) => {
                    let fixed = frame.effective_pin(frame.columns[idx].column());
                    let mut end = idx + 1;
                    while end < frame.columns.len()
                        && memberships[end] == Some(group_id)
                        && frame.effective_pin(frame.columns[end].column()) == fixed
                    {
                        end += 1;
                    }
                    let span = (end - idx) as u32;
                    group_cell(frame, group_id, idx, end, span, fixed, s);
                    idx = end;
                }
            }
        }
        actions_header(frame, Some(2), s);
    });

    let leaf_attrs = AttrBag::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .data("header-level", "leaf");
    let leaf_body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        for (pos, membership) in memberships.iter().enumerate() {
            if membership.is_some() {
                header_cell(frame, pos, frame.columns[pos].column(), None, s);
            }
        }
    });

    sink.render(crate::view! {
        <tr ..&top_attrs>{&top_body}</tr>
        <tr ..&leaf_attrs>{&leaf_body}</tr>
    });
    true
}

fn group_of(frame: &Frame<'_>, name: &str) -> Option<usize> {
    frame
        .table
        .column_groups
        .iter()
        .position(|group| group.columns.iter().any(|item| item == name))
}

fn group_cell(
    frame: &Frame<'_>,
    group_id: usize,
    start: usize,
    end: usize,
    span: u32,
    fixed: Option<ColumnFixed>,
    sink: &mut RenderSink<'_>,
) {
    let group = &frame.table.column_groups[group_id];
    let label = group.label.get(&frame.ctx);
    let sticky = group_sticky(frame, start, end, fixed);
    let mut attrs = AttrBag::new()
        .class(ElementKind::TABLE_HEADER_CELL.default_classes())
        .class("kxed-table-column-group")
        .class("kxed-table-group-col");
    if let Some(align) = group.align {
        attrs = attrs.class(align_class(align));
    }
    let attrs = sticky
        .styled(attrs)
        .attr("scope", "colgroup")
        .attr("colspan", span.to_string());
    sink.render(crate::view! {
        <th ..&attrs>{&label}</th>
    });
}

/// 组头在固定列上的 sticky 偏移与边缘阴影：Start 取组内首列偏移、末列边缘；End 取组内末列偏移、首列边缘。
fn group_sticky(frame: &Frame<'_>, start: usize, end: usize, fixed: Option<ColumnFixed>) -> Sticky {
    match fixed {
        Some(ColumnFixed::Start) => {
            let mut sticky = frame.sticky(start).clone();
            let is_edge = frame.columns[end..]
                .iter()
                .all(|later| frame.effective_pin(later.column()) != Some(ColumnFixed::Start));
            sticky.classes = if is_edge {
                vec![FIXED_START, FIXED_START_EDGE]
            } else {
                vec![FIXED_START]
            };
            sticky
        }
        Some(ColumnFixed::End) => {
            let mut sticky = frame.sticky(end - 1).clone();
            let is_edge = frame.columns[..start]
                .iter()
                .all(|earlier| frame.effective_pin(earlier.column()) != Some(ColumnFixed::End));
            sticky.classes = if is_edge {
                vec![FIXED_END, FIXED_END_EDGE]
            } else {
                vec![FIXED_END]
            };
            sticky
        }
        None => Sticky::default(),
    }
}

const fn align_class(align: ColumnAlign) -> &'static str {
    match align {
        ColumnAlign::Start => "kxed-align-start",
        ColumnAlign::Center => "kxed-align-center",
        ColumnAlign::End => "kxed-align-end",
    }
}
