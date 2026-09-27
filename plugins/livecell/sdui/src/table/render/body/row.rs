//! 一行的渲染：拖拽把手、行选择、单元格与行动作。

use super::Frame;
use crate::schema::{ClosureCtx, Color, ElementKind, Size, Variant};
use crate::table::column::{PreparedColumn, RecordLink, TableColumn};
use crate::table::records::Record;
use crate::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlTd, HtmlTr, ToHtml};
use serde_json::{json, Value};

pub(super) fn render(frame: &Frame<'_>, record: &Record, index: usize) -> Html {
    let selected = frame.selected.iter().any(|key| key == record.key());
    let row_ctx = frame.ctx.for_record(record.value());
    let link = record_link(frame, &row_ctx, record);
    let mut row = HtmlTr::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .data("livecell-key", format!("row:{}", record.key()));
    if selected {
        row = row.aria("selected", "true");
    }
    if frame.table.rows.reorderable {
        row = draggable(row, index, record.key()).child(reorder_cell(frame, index, record.key()));
    }
    if frame.table.rows.selectable {
        row = row.child(select_cell(frame, record, selected));
    }
    for column in &frame.columns {
        row = row.child(cell(frame, *column, &row_ctx, record, &link));
    }
    if let Some(source) = &frame.table.rows.actions {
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

fn cell(
    frame: &Frame<'_>,
    column: &dyn TableColumn,
    ctx: &ClosureCtx<'_>,
    record: &Record,
    link: &RecordLink,
) -> Html {
    let chrome = column.column();
    let prepared =
        PreparedColumn::new(chrome, *ctx, record, &frame.field_root).with_record_link(link);
    let mut cell = HtmlTd::new().with_attributes(chrome.cell_attributes(ctx));
    if let Some(text) = &chrome.description_above {
        cell = with_description(cell, &text.get(ctx));
    }
    cell = cell.child(column.cell(&prepared));
    if let Some(text) = &chrome.description_below {
        cell = with_description(cell, &text.get(ctx));
    }
    cell.to_html().with_assets(&chrome.assets)
}

fn with_description(cell: HtmlTd, text: &str) -> HtmlTd {
    if text.is_empty() {
        return cell;
    }
    cell.child(
        HtmlDiv::new()
            .class(ElementKind::TABLE_DESCRIPTION.default_classes())
            .child(Html::text(text)),
    )
}

/// 整行点击行为：URL 优先于动作，能写成地址的行为要保持可分享、可回退。
fn record_link(frame: &Frame<'_>, ctx: &ClosureCtx<'_>, record: &Record) -> RecordLink {
    let rows = &frame.table.rows;
    if let Some(url) = &rows.record_url {
        let url = url.get(ctx);
        if !url.is_empty() {
            return RecordLink::url(&url, rows.record_url_new_tab);
        }
    }
    let Some(action) = &rows.record_action else {
        return RecordLink::default();
    };
    let action = action.get(ctx);
    if action.is_empty() {
        return RecordLink::default();
    }
    let params = match &rows.record_arguments {
        Some(arguments) => arguments.get(ctx),
        None => vec![Value::from(record.key())],
    };
    RecordLink::action(action, &params)
}

/// 拖拽落点只有在 drop 那一刻才知道，Alpine 因此先改写隐藏按钮的参数再触发它的点击，
/// 重排复用同一条 delegated click 通道，不需要浏览器 runtime 认识 drag 事件。
/// 参数带上被拖行的 key，服务端按 key 在应用时的这一页里找行。
fn draggable(row: HtmlTr, index: usize, key: &str) -> HtmlTr {
    let key = Value::from(key);
    row.attr("draggable", "true")
        .attr("x-on:dragstart", format!("kxedFrom = [{index}, {key}]"))
        .attr("x-on:dragover.prevent", "kxedFrom !== null")
        .attr(
            "x-on:drop.prevent",
            format!("$refs.kxedReorder.dataset.livecellParams = JSON.stringify([kxedFrom[0], {index}, kxedFrom[1]]); $refs.kxedReorder.click()"),
        )
}

/// 拖拽之外还给一对上移下移按钮：只能拖的重排对键盘用户等于没有。
fn reorder_cell(frame: &Frame<'_>, index: usize, key: &str) -> Html {
    let last = frame.state.records().len().saturating_sub(1);
    let up = frame.table.rows.move_up_label.get(&frame.ctx);
    let down = frame.table.rows.move_down_label.get(&frame.ctx);
    let moves = |to: usize| json!([index, to, key]);
    HtmlTd::new()
        .class(ElementKind::TABLE_REORDER_HANDLE.default_classes())
        .child(step(frame, &up, moves(index.saturating_sub(1)), index > 0))
        .child(step(
            frame,
            &down,
            moves(index.saturating_add(1)),
            index < last,
        ))
        .to_html()
}

fn step(frame: &Frame<'_>, label: &str, params: Value, enabled: bool) -> Html {
    let mut button = HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Gray.class())
        .class(Size::Small.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .r#type("button")
        .child(Html::text(label));
    if enabled {
        button = button
            .data("livecell-click", frame.state.reorder_action())
            .data("livecell-params", params.to_string());
    } else {
        button = button.disabled();
    }
    button.to_html()
}

/// 行选择框按 array 形状回传：浏览器在 `data-livecell-field` 范围内收集同一条
/// model 上全部勾中的 value，一次更新写回当前页选中的全部 key。
fn select_cell(frame: &Frame<'_>, record: &Record, selected: bool) -> Html {
    let mut control = HtmlInput::new()
        .class(ElementKind::CHECKBOX.default_classes())
        .r#type("checkbox")
        .value(record.key())
        .aria("label", frame.table.rows.select_row_label.get(&frame.ctx))
        .data("livecell-model", frame.state.selected_target())
        .data("livecell-value", "array")
        .data("livecell-events", "change");
    if selected {
        control = control.checked();
    }
    HtmlTd::new()
        .class(ElementKind::TABLE_CELL.default_classes())
        .child(control)
        .to_html()
}
