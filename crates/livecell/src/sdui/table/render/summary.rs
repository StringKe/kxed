//! 汇总行：整表汇总与自定义合计行落在 `<tfoot>`，组汇总跟在各组末尾。自定义合计行支持服务端闭包计算加权比率或直接提供数据行。

use super::Frame;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::column::ColumnAlign;
use crate::sdui::table::summary::SummaryRow;
use crate::sdui::{Html, HtmlSpan, HtmlTd, HtmlTfoot, HtmlTr, ToHtml};
use serde_json::Value;

pub(super) fn footer(frame: &Frame<'_>) -> Option<Html> {
    let mut rows = Vec::new();
    if frame.has_summary() && frame.state.snapshot().has_summaries() {
        let values = frame.state.snapshot().summaries_value();
        rows.push(row(frame, &values));
    }
    let has_data = !frame.state.records().is_empty() || frame.state.snapshot().has_summaries();
    if has_data {
        for custom in &frame.table.rows.summary_rows {
            if let Some(rendered) = custom_row(frame, custom) {
                rows.push(rendered);
            }
        }
    }
    if rows.is_empty() {
        return None;
    }
    Some(HtmlTfoot::new().children(rows).to_html())
}

fn custom_row(frame: &Frame<'_>, custom: &SummaryRow) -> Option<Html> {
    let resolved = custom.resolve(frame.state.records(), frame.state.snapshot());
    let row_label = custom.row_label(&frame.ctx);
    if resolved.is_empty() && row_label.is_none() {
        return None;
    }
    let values = frame.state.snapshot().summaries_value();
    let ctx = frame.ctx.for_record(&values);
    let mut line = HtmlTr::new()
        .class(ElementKind::TABLE_SUMMARY.default_classes())
        .data("summary-kind", "custom");
    for index in 0..frame.leading() {
        line = line.child(
            HtmlTd::new()
                .with_attributes(frame.lead(index, ElementKind::TABLE_SUMMARY_CELL))
                .to_html(),
        );
    }
    for (position, column) in frame.columns.iter().enumerate() {
        let chrome = column.column();
        let sticky = frame.sticky(position);
        let mut attrs = sticky.apply(chrome.summary_attributes_with(&ctx, &sticky.style));
        let mut cell = HtmlTd::new();
        if let Some(item) = resolved.get(&chrome.name) {
            if let Some(align) = item.alignment() {
                attrs = attrs.class(align_class(align));
            }
            if let Some(label) = item.label_text(&ctx) {
                cell = cell.child(
                    HtmlSpan::new()
                        .class(ElementKind::TABLE_DESCRIPTION.default_classes())
                        .child(Html::text(&label)),
                );
            }
            cell = cell.child(Html::text(&item.value_text(&ctx)));
        } else if position == 0 {
            if let Some(label) = &row_label {
                cell = cell.child(
                    HtmlSpan::new()
                        .class(ElementKind::TABLE_DESCRIPTION.default_classes())
                        .child(Html::text(label)),
                );
            }
        }
        line = line.child(cell.with_attributes(attrs));
    }
    if frame.table.rows.actions.is_some() {
        let attributes = frame.actions_sticky().styled(
            crate::sdui::HtmlAttributes::new()
                .class(ElementKind::TABLE_SUMMARY_CELL.default_classes()),
        );
        line = line.child(HtmlTd::new().with_attributes(attributes).to_html());
    }
    Some(line.to_html())
}

const fn align_class(align: ColumnAlign) -> &'static str {
    match align {
        ColumnAlign::Start => "kxed-align-start",
        ColumnAlign::Center => "kxed-align-center",
        ColumnAlign::End => "kxed-align-end",
    }
}

/// 汇总闭包的求值根换成汇总值映射：列的 summary 按列名取值，与单元格闭包同一套路径规则。
pub(in crate::sdui::table::render) fn row(frame: &Frame<'_>, values: &Value) -> Html {
    let ctx = frame.ctx.for_record(values);
    let mut line = HtmlTr::new().class(ElementKind::TABLE_SUMMARY.default_classes());
    for index in 0..frame.leading() {
        line = line.child(
            HtmlTd::new()
                .with_attributes(frame.lead(index, ElementKind::TABLE_SUMMARY_CELL))
                .to_html(),
        );
    }
    for (position, column) in frame.columns.iter().enumerate() {
        let chrome = column.column();
        let sticky = frame.sticky(position);
        let mut cell = HtmlTd::new()
            .with_attributes(sticky.apply(chrome.summary_attributes_with(&ctx, &sticky.style)));
        if let Some(summary) = &chrome.summary {
            if let Some(label) = &chrome.summary_label {
                cell = cell.child(
                    HtmlSpan::new()
                        .class(ElementKind::TABLE_DESCRIPTION.default_classes())
                        .child(Html::text(&label.get(&ctx))),
                );
            }
            cell = cell.child(Html::text(&summary.get(&ctx)));
        }
        line = line.child(cell);
    }
    if frame.table.rows.actions.is_some() {
        let attributes = frame.actions_sticky().styled(
            crate::sdui::HtmlAttributes::new()
                .class(ElementKind::TABLE_SUMMARY_CELL.default_classes()),
        );
        line = line.child(HtmlTd::new().with_attributes(attributes).to_html());
    }
    line.to_html()
}
