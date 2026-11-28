//! 汇总行：整表汇总落在 `<tfoot>`，组汇总跟在各组末尾。汇总值由 `RecordPage` 提供，列只声明怎么渲染这个值，翻页因此不会改变汇总。

use super::Frame;
use crate::sdui::schema::ElementKind;
use crate::sdui::{Html, HtmlSpan, HtmlTd, HtmlTfoot, HtmlTr, ToHtml};
use serde_json::Value;

pub(super) fn footer(frame: &Frame<'_>) -> Option<Html> {
    if !frame.has_summary() || !frame.state.snapshot().has_summaries() {
        return None;
    }
    let values = frame.state.snapshot().summaries_value();
    Some(HtmlTfoot::new().child(row(frame, &values)).to_html())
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
