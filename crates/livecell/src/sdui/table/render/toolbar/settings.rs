//! 列设置面板：显隐勾选与列顺序。勾选状态写进 `<表>_cols`，顺序写进 `<表>_order`，两者都是 URL 状态，分享链接、浏览器回退与换进程重挂之后按同一套列设置渲染。

use super::super::{toggled_on, Frame};
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::table::column::Column;
use crate::sdui::table::state::COLUMN_MOVE;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};
use serde_json::json;

/// 收起的列也要渲染出自己的勾选框：浏览器按 array 形状收集同一条 model 上全部勾中的 value，缺席的列会被当成「取消勾选」而永远回不来。
pub(super) fn panel(frame: &Frame<'_>, sink: &mut RenderSink<'_>) -> bool {
    let table = frame.table;
    let reorder = table.view.reorderable_columns;
    let pinnable = table.view.pinnable_columns;
    let columns = ordered(frame);
    let last = columns.len().saturating_sub(1);
    let active_columns: Vec<(usize, &Column)> = columns
        .into_iter()
        .enumerate()
        .filter(|(_, column)| column.toggleable || reorder || pinnable)
        .collect();
    if active_columns.is_empty() {
        return false;
    }
    let details_attrs = AttrBag::new().class(ElementKind::TABLE_COLUMN_TOGGLE.default_classes());
    sink.buf.push_static("<details");
    details_attrs.write_to(sink.buf);
    sink.buf.push_static("><summary>");
    sink.buf
        .push_escaped(&table.toolbar.columns_label.get(&frame.ctx));
    sink.buf.push_static("</summary>");
    let body_attrs = AttrBag::new()
        .data("livecell-field", frame.state.columns_path())
        .data("placement", "bottom-end");
    sink.buf.push_static("<div");
    body_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    for (position, column) in active_columns {
        let label = column.header_label(&frame.ctx);
        sink.buf
            .push_static("<div class=\"kxed-table-column-setting\">");
        if column.toggleable {
            toggle_box(frame, &label, column, sink);
        } else {
            sink.buf.push_static("<span>");
            sink.buf.push_escaped(&label);
            sink.buf.push_static("</span>");
        }
        if reorder {
            move_button(frame, column, -1, position > 0, sink);
            move_button(frame, column, 1, position < last, sink);
        }
        if pinnable {
            super::columns::pin_controls(frame, column, sink);
        }
        sink.buf.push_static("</div>");
    }
    sink.buf.push_static("</div></details>");
    true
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

fn toggle_box(frame: &Frame<'_>, label: &str, column: &Column, sink: &mut RenderSink<'_>) {
    let mut control = AttrBag::new().class(ElementKind::CHECKBOX.default_classes());
    if toggled_on(frame.table, column) {
        control = control.boolean("checked", true);
    }
    control = control
        .data("livecell-debounce", "0")
        .data("livecell-events", "change")
        .data("livecell-model", frame.state.columns_target())
        .data("livecell-value", "array")
        .attr("type", "checkbox")
        .attr("value", &column.name);
    let label_attrs = AttrBag::new().class(ElementKind::CHECKBOX_FIELD.default_classes());
    sink.buf.push_static("<label");
    label_attrs.write_to(sink.buf);
    sink.buf.push_static("><input");
    control.write_to(sink.buf);
    sink.buf.push_static("><span>");
    sink.buf.push_escaped(label);
    sink.buf.push_static("</span></label>");
}

/// 上下移只发意图，服务端相对应用时的顺序挪一格，同一次渲染上连点两次挪两格。
fn move_button(
    frame: &Frame<'_>,
    column: &Column,
    by: i64,
    enabled: bool,
    sink: &mut RenderSink<'_>,
) {
    let (earlier, later) = &frame.table.view.move_column_labels;
    let label = if by < 0 { earlier } else { later }.get(&frame.ctx);
    let mut attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .data("kxed-size", "sm")
        .attr("type", "button")
        .aria(
            "label",
            format!("{label}: {}", column.header_label(&frame.ctx)),
        );
    if enabled {
        let intent = json!({ COLUMN_MOVE: column.name, "by": by });
        attrs = attrs
            .data("livecell-update", frame.state.order_target())
            .data("livecell-update-value", intent.to_string())
            .data("livecell-optimistic", "false");
    } else {
        attrs = attrs.boolean("disabled", true);
    }
    sink.buf.push_static("<button");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(&label);
    sink.buf.push_static("</button>");
}
