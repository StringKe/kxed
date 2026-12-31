//! 汇总行：整表汇总与自定义合计行落在 `<tfoot>`，组汇总跟在各组末尾。自定义合计行支持服务端闭包计算加权比率或直接提供数据行。

use super::Frame;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::column::ColumnAlign;
use crate::sdui::table::summary::SummaryCell;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn footer(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let has_table_summary = frame.has_summary() && frame.state.snapshot().has_summaries();
    let has_data = !frame.state.records().is_empty() || frame.state.snapshot().has_summaries();
    let custom_rows: Vec<(BTreeMap<String, SummaryCell>, Option<String>)> = if has_data {
        frame
            .table
            .rows
            .summary_rows
            .iter()
            .filter_map(|custom| {
                let resolved = custom.resolve(frame.state.records(), frame.state.snapshot());
                let row_label = custom.row_label(&frame.ctx);
                if resolved.is_empty() && row_label.is_none() {
                    None
                } else {
                    Some((resolved, row_label))
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    if !has_table_summary && custom_rows.is_empty() {
        return;
    }
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if has_table_summary {
            let values = frame.state.snapshot().summaries_value();
            row(frame, &values, s);
        }
        for (resolved, row_label) in &custom_rows {
            write_custom_row(frame, resolved, row_label.as_deref(), s);
        }
    });
    sink.render(crate::view! {
        <tfoot>{&body}</tfoot>
    });
}

fn write_custom_row(
    frame: &Frame<'_>,
    resolved: &BTreeMap<String, SummaryCell>,
    row_label: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let values = frame.state.snapshot().summaries_value();
    let ctx = frame.ctx.for_record(&values);
    let tr_attrs = AttrBag::new()
        .class(ElementKind::TABLE_SUMMARY.default_classes())
        .data("summary-kind", "custom");
    let leading_cells: Vec<AttrBag> = (0..frame.leading())
        .map(|index| frame.lead(index, ElementKind::TABLE_SUMMARY_CELL))
        .collect();
    let desc_class = ElementKind::TABLE_DESCRIPTION.default_classes();
    let data_cells: Vec<(AttrBag, Option<String>, Option<String>)> = frame
        .columns
        .iter()
        .enumerate()
        .map(|(position, column)| {
            let chrome = column.column();
            let sticky = frame.sticky(position);
            let mut attrs = sticky.apply(chrome.summary_attributes_with(&ctx, &sticky.style));
            let item = resolved.get(&chrome.name);
            if let Some(item) = item {
                if let Some(align) = item.alignment() {
                    attrs = attrs.class(align_class(align));
                }
                let value = item.value_text(&ctx);
                (
                    stack_attrs(frame, position, &value, attrs),
                    item.label_text(&ctx),
                    Some(value),
                )
            } else if position == 0 {
                (attrs, row_label.map(str::to_string), None)
            } else {
                (attrs, None, None)
            }
        })
        .collect();
    let actions_attrs = frame.table.rows.actions.is_some().then(|| {
        frame
            .actions_sticky()
            .styled(AttrBag::new().class(ElementKind::TABLE_SUMMARY_CELL.default_classes()))
    });
    let actions_ref = actions_attrs.as_ref();
    sink.render(crate::view! {
        <tr ..&tr_attrs>
            @for (idx, attrs) in leading_cells.iter().enumerate() key=idx {
                <td ..attrs></td>
            }
            @for (idx, (attrs, label, value)) in data_cells.iter().enumerate() key=idx {
                <td ..attrs>
                    @if let Some(label) = label {
                        <span class={desc_class}>{label}</span>
                    }
                    @if let Some(value) = value {
                        {value}
                    }
                </td>
            }
            @if let Some(attrs) = actions_ref {
                <td ..attrs></td>
            }
        </tr>
    });
}

/// 堆叠成卡片后没有表头，有值的汇总格自己带列名；标题列的汇总值（多为「合计」）做卡片标题。
fn stack_attrs(frame: &Frame<'_>, position: usize, value: &str, attrs: AttrBag) -> AttrBag {
    if !frame.table.view.stack_narrow || value.is_empty() {
        attrs
    } else if frame.stack_title() == Some(position) {
        attrs.data("stack-title", "")
    } else {
        attrs.data("label", frame.header_label(position))
    }
}

const fn align_class(align: ColumnAlign) -> &'static str {
    match align {
        ColumnAlign::Start => "kxed-align-start",
        ColumnAlign::Center => "kxed-align-center",
        ColumnAlign::End => "kxed-align-end",
    }
}

/// 汇总行的一格。`value` 与 `parts` 只有一个有内容：只有一段时按普通文字输出，几段的才逐段包一层。
struct RenderedCell {
    attrs: AttrBag,
    label: Option<String>,
    value: Option<String>,
    parts: Vec<String>,
}

/// 汇总闭包的求值根换成汇总值映射：列的 summary 按列名取值，与单元格闭包同一套路径规则。
pub(in crate::sdui::table::render) fn row(
    frame: &Frame<'_>,
    values: &Value,
    sink: &mut RenderSink<'_>,
) {
    let ctx = frame.ctx.for_record(values);
    let tr_attrs = AttrBag::new().class(ElementKind::TABLE_SUMMARY.default_classes());
    let leading_cells: Vec<AttrBag> = (0..frame.leading())
        .map(|index| frame.lead(index, ElementKind::TABLE_SUMMARY_CELL))
        .collect();
    let desc_class = ElementKind::TABLE_DESCRIPTION.default_classes();
    let data_cells: Vec<RenderedCell> = frame
        .columns
        .iter()
        .enumerate()
        .map(|(position, column)| {
            let chrome = column.column();
            let sticky = frame.sticky(position);
            let attrs = sticky.apply(chrome.summary_attributes_with(&ctx, &sticky.style));
            if let Some(summary) = &chrome.summary {
                let label = chrome.summary_label.as_ref().map(|l| l.get(&ctx));
                let value = summary.get(&ctx);
                let attrs = stack_attrs(frame, position, &value, attrs);
                let parts = chrome
                    .summary_parts
                    .as_ref()
                    .map(|parts| parts.get(&ctx))
                    .filter(|parts| parts.len() > 1)
                    .unwrap_or_default();
                let value = parts.is_empty().then_some(value);
                RenderedCell {
                    attrs,
                    label,
                    value,
                    parts,
                }
            } else {
                RenderedCell {
                    attrs,
                    label: None,
                    value: None,
                    parts: Vec::new(),
                }
            }
        })
        .collect();
    let actions_attrs = frame.table.rows.actions.is_some().then(|| {
        frame
            .actions_sticky()
            .styled(AttrBag::new().class(ElementKind::TABLE_SUMMARY_CELL.default_classes()))
    });
    let actions_ref = actions_attrs.as_ref();
    sink.render(crate::view! {
        <tr ..&tr_attrs>
            @for (idx, attrs) in leading_cells.iter().enumerate() key=idx {
                <td ..attrs></td>
            }
            @for (idx, cell) in data_cells.iter().enumerate() key=idx {
                <td ..&cell.attrs>
                    @if let Some(label) = &cell.label {
                        <span class={desc_class}>{label}</span>
                    }
                    @if let Some(value) = &cell.value {
                        {value}
                    }
                    @for (part_idx, part) in cell.parts.iter().enumerate() key=part_idx {
                        @if part_idx > 0 {
                            <span class="kxed-table-summary-separator">{" / "}</span>
                        }
                        <span class="kxed-table-summary-part">{part}</span>
                    }
                </td>
            }
            @if let Some(attrs) = actions_ref {
                <td ..attrs></td>
            }
        </tr>
    });
}
