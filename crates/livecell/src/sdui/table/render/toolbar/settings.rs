//! 列设置面板：显隐勾选与列顺序。勾选状态写进 `<表>_cols`，顺序写进 `<表>_order`，两者都是 URL 状态，分享链接、浏览器回退与换进程重挂之后按同一套列设置渲染。

use super::super::{toggled_on, Frame};
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::table::column::Column;
use crate::sdui::table::state::COLUMN_MOVE;
use crate::sdui::{
    Html, HtmlButton, HtmlDetails, HtmlDiv, HtmlInput, HtmlLabel, HtmlSpan, HtmlSummary, ToHtml,
};
use serde_json::json;

/// 收起的列也要渲染出自己的勾选框：浏览器按 array 形状收集同一条 model 上全部勾中的 value，缺席的列会被当成「取消勾选」而永远回不来。
pub(super) fn panel(frame: &Frame<'_>) -> Option<Html> {
    let table = frame.table;
    let reorder = table.view.reorderable_columns;
    let pinnable = table.view.pinnable_columns;
    let columns = ordered(frame);
    let last = columns.len().saturating_sub(1);
    let mut entries = Vec::new();
    for (position, column) in columns.iter().enumerate() {
        if !column.toggleable && !reorder && !pinnable {
            continue;
        }
        let label = column.header_label(&frame.ctx);
        let control = if column.toggleable {
            toggle_box(frame, &label, column)
        } else {
            HtmlSpan::new().child(Html::text(&label)).to_html()
        };
        let mut row = HtmlDiv::new()
            .class("kxed-table-column-setting")
            .child(control);
        if reorder {
            row = row
                .child(move_button(frame, column, -1, position > 0))
                .child(move_button(frame, column, 1, position < last));
        }
        if pinnable {
            row = row.child(super::columns::pin_controls(frame, column));
        }
        entries.push(row.to_html());
    }
    if entries.is_empty() {
        return None;
    }
    Some(
        HtmlDetails::new()
            .class(ElementKind::TABLE_COLUMN_TOGGLE.default_classes())
            .child(
                HtmlSummary::new().child(Html::text(&table.toolbar.columns_label.get(&frame.ctx))),
            )
            .child(
                HtmlDiv::new()
                    .data("livecell-field", frame.state.columns_path())
                    .data("placement", "bottom-end")
                    .children(entries),
            )
            .to_html(),
    )
}

/// 面板按用户排过的顺序列出全部在场的列，不做固定列的分区：面板排的是偏好顺序。
fn ordered<'a>(frame: &Frame<'a>) -> Vec<&'a Column> {
    let mut columns: Vec<&Column> = frame
        .table
        .columns
        .iter()
        .map(|column| column.column())
        .filter(|column| column.visible.get(&frame.ctx))
        .collect();
    if let Some(order) = frame.state.query().column_order() {
        let rank = |name: &str| {
            order
                .iter()
                .position(|item| item == name)
                .unwrap_or(order.len())
        };
        columns.sort_by_key(|column| rank(&column.name));
    }
    columns
}

fn toggle_box(frame: &Frame<'_>, label: &str, column: &Column) -> Html {
    let mut control = HtmlInput::new()
        .class(ElementKind::CHECKBOX.default_classes())
        .r#type("checkbox")
        .value(&column.name)
        .data("livecell-model", frame.state.columns_target())
        .data("livecell-value", "array")
        .data("livecell-events", "change")
        .data("livecell-debounce", "0");
    if toggled_on(frame.table, column) {
        control = control.checked();
    }
    HtmlLabel::new()
        .class(ElementKind::CHECKBOX_FIELD.default_classes())
        .child(control)
        .child(HtmlSpan::new().child(Html::text(label)))
        .to_html()
}

/// 上下移只发意图，服务端相对应用时的顺序挪一格，同一次渲染上连点两次挪两格。
fn move_button(frame: &Frame<'_>, column: &Column, by: i64, enabled: bool) -> Html {
    let (earlier, later) = &frame.table.view.move_column_labels;
    let label = if by < 0 { earlier } else { later }.get(&frame.ctx);
    let mut button = HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .data("kxed-size", "sm")
        .r#type("button")
        .aria(
            "label",
            format!("{label}: {}", column.header_label(&frame.ctx)),
        )
        .child(Html::text(&label));
    if enabled {
        let intent = json!({ COLUMN_MOVE: column.name, "by": by });
        button = button
            .data("livecell-update", frame.state.order_target())
            .data("livecell-update-value", intent.to_string())
            .data("livecell-optimistic", "false");
    } else {
        button = button.disabled();
    }
    button.to_html()
}
