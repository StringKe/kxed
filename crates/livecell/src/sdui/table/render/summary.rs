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
    let mut opened = false;
    if has_table_summary {
        sink.buf.push_static("<tfoot>");
        opened = true;
        let values = frame.state.snapshot().summaries_value();
        row(frame, &values, sink);
    }
    if has_data {
        for custom in &frame.table.rows.summary_rows {
            let resolved = custom.resolve(frame.state.records(), frame.state.snapshot());
            let row_label = custom.row_label(&frame.ctx);
            if resolved.is_empty() && row_label.is_none() {
                continue;
            }
            if !opened {
                sink.buf.push_static("<tfoot>");
                opened = true;
            }
            write_custom_row(frame, &resolved, row_label.as_deref(), sink);
        }
    }
    if opened {
        sink.buf.push_static("</tfoot>");
    }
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
    sink.buf.push_static("<tr");
    tr_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    for index in 0..frame.leading() {
        sink.buf.push_static("<td");
        frame
            .lead(index, ElementKind::TABLE_SUMMARY_CELL)
            .write_to(sink.buf);
        sink.buf.push_static("></td>");
    }
    for (position, column) in frame.columns.iter().enumerate() {
        let chrome = column.column();
        let sticky = frame.sticky(position);
        let mut attrs = sticky.apply(chrome.summary_attributes_with(&ctx, &sticky.style));
        let item = resolved.get(&chrome.name);
        if let Some(item) = item {
            if let Some(align) = item.alignment() {
                attrs = attrs.class(align_class(align));
            }
        }
        sink.buf.push_static("<td");
        attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        if let Some(item) = item {
            if let Some(label) = item.label_text(&ctx) {
                sink.buf.push_static("<span class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::TABLE_DESCRIPTION.default_classes());
                sink.buf.push_static("\">");
                sink.buf.push_escaped(&label);
                sink.buf.push_static("</span>");
            }
            sink.buf.push_escaped(&item.value_text(&ctx));
        } else if position == 0 {
            if let Some(label) = row_label {
                sink.buf.push_static("<span class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::TABLE_DESCRIPTION.default_classes());
                sink.buf.push_static("\">");
                sink.buf.push_escaped(label);
                sink.buf.push_static("</span>");
            }
        }
        sink.buf.push_static("</td>");
    }
    if frame.table.rows.actions.is_some() {
        let attributes = frame
            .actions_sticky()
            .styled(AttrBag::new().class(ElementKind::TABLE_SUMMARY_CELL.default_classes()));
        sink.buf.push_static("<td");
        attributes.write_to(sink.buf);
        sink.buf.push_static("></td>");
    }
    sink.buf.push_static("</tr>");
}

const fn align_class(align: ColumnAlign) -> &'static str {
    match align {
        ColumnAlign::Start => "kxed-align-start",
        ColumnAlign::Center => "kxed-align-center",
        ColumnAlign::End => "kxed-align-end",
    }
}

/// 汇总闭包的求值根换成汇总值映射：列的 summary 按列名取值，与单元格闭包同一套路径规则。
pub(in crate::sdui::table::render) fn row(
    frame: &Frame<'_>,
    values: &Value,
    sink: &mut RenderSink<'_>,
) {
    let ctx = frame.ctx.for_record(values);
    let tr_attrs = AttrBag::new().class(ElementKind::TABLE_SUMMARY.default_classes());
    sink.buf.push_static("<tr");
    tr_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    for index in 0..frame.leading() {
        sink.buf.push_static("<td");
        frame
            .lead(index, ElementKind::TABLE_SUMMARY_CELL)
            .write_to(sink.buf);
        sink.buf.push_static("></td>");
    }
    for (position, column) in frame.columns.iter().enumerate() {
        let chrome = column.column();
        let sticky = frame.sticky(position);
        let attrs = sticky.apply(chrome.summary_attributes_with(&ctx, &sticky.style));
        sink.buf.push_static("<td");
        attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        if let Some(summary) = &chrome.summary {
            if let Some(label) = &chrome.summary_label {
                sink.buf.push_static("<span class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::TABLE_DESCRIPTION.default_classes());
                sink.buf.push_static("\">");
                sink.buf.push_escaped(&label.get(&ctx));
                sink.buf.push_static("</span>");
            }
            sink.buf.push_escaped(&summary.get(&ctx));
        }
        sink.buf.push_static("</td>");
    }
    if frame.table.rows.actions.is_some() {
        let attributes = frame
            .actions_sticky()
            .styled(AttrBag::new().class(ElementKind::TABLE_SUMMARY_CELL.default_classes()));
        sink.buf.push_static("<td");
        attributes.write_to(sink.buf);
        sink.buf.push_static("></td>");
    }
    sink.buf.push_static("</tr>");
}
