//! 表体：数据行、行选择、行动作与空态错误态。每行带稳定的 `data-livewire-key`，
//! morph 因此按记录身份复用 DOM，而不是按位置把第 2 行的输入焦点搬到第 3 行。

use super::Frame;
use crate::schema::ElementKind;
use crate::table::column::PreparedColumn;
use crate::table::records::Record;
use crate::{Html, HtmlDiv, HtmlInput, HtmlTbody, HtmlTd, HtmlTr, ToHtml};

pub(super) fn render(frame: &Frame<'_>) -> Html {
    let mut body = HtmlTbody::new().class(ElementKind::TABLE_BODY.default_classes());
    if let Some(error) = frame.state.status().error() {
        body = body.child(notice(
            frame,
            ElementKind::TABLE_ERROR,
            error.message(),
            true,
        ));
    }
    let records = frame.state.records();
    if records.is_empty() {
        let message = frame.table.empty_message.get(&frame.ctx);
        return body
            .child(notice(frame, ElementKind::TABLE_EMPTY, &message, false))
            .to_html();
    }
    for record in records {
        body = body.child(row(frame, record));
    }
    body.to_html()
}

fn row(frame: &Frame<'_>, record: &Record) -> Html {
    let selected = frame.selected.iter().any(|key| key == record.key());
    let row_ctx = frame.ctx.for_record(record.value());
    let mut row = HtmlTr::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .data("livewire-key", format!("row:{}", record.key()));
    if selected {
        row = row.aria("selected", "true");
    }
    if frame.table.selectable {
        row = row.child(select_cell(frame, record, selected));
    }
    for column in &frame.columns {
        let chrome = column.column();
        let prepared = PreparedColumn::new(chrome, row_ctx, record, &frame.field_root);
        row = row.child(
            HtmlTd::new()
                .with_attributes(chrome.cell_attributes(&row_ctx))
                .child(column.cell(&prepared))
                .to_html()
                .with_assets(&chrome.assets),
        );
    }
    if let Some(source) = &frame.table.row_actions {
        row = row.child(
            HtmlTd::new()
                .class(ElementKind::TABLE_CELL.default_classes())
                .child(
                    HtmlDiv::new()
                        .class(ElementKind::TABLE_ROW_ACTIONS.default_classes())
                        .child(source.get(&row_ctx).render(&row_ctx)),
                ),
        );
    }
    row.to_html()
}

/// 行选择框按 array 形状回传：浏览器在 `data-livewire-field` 范围内收集同一条
/// model 上全部勾中的 value，一次更新写回当前页选中的全部 key。
fn select_cell(frame: &Frame<'_>, record: &Record, selected: bool) -> Html {
    let mut control = HtmlInput::new()
        .class(ElementKind::CHECKBOX.default_classes())
        .r#type("checkbox")
        .value(record.key())
        .aria("label", frame.table.select_row_label.get(&frame.ctx))
        .data("livewire-model", frame.state.selected_target())
        .data("livewire-value", "array")
        .data("livewire-events", "change");
    if selected {
        control = control.checked();
    }
    HtmlTd::new()
        .class(ElementKind::TABLE_CELL.default_classes())
        .child(control)
        .to_html()
}

fn notice(frame: &Frame<'_>, kind: ElementKind, message: &str, alert: bool) -> Html {
    let mut cell = HtmlTd::new()
        .class(kind.default_classes())
        .colspan(frame.span())
        .child(Html::text(message));
    if alert {
        cell = cell.role("alert");
    }
    HtmlTr::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .child(cell)
        .to_html()
}
