//! 列管理面板中的运行时固定列控件：支持把任意列固定到左侧、右侧或取消固定，触发 `$table.<表>.pin_column` 并同步进 URL。

use super::super::Frame;
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::table::column::{Column, ColumnFixed};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};
use serde_json::json;

/// 渲染单列的「固定左侧 / 固定右侧 / 取消固定」按钮组。
pub(super) fn pin_controls(frame: &Frame<'_>, column: &Column, sink: &mut RenderSink<'_>) {
    let current = frame.effective_pin(column);
    let pin_start = frame.ctx.sdui("sdui-table-pin-left");
    let pin_end = frame.ctx.sdui("sdui-table-pin-right");
    let unpin = frame.ctx.sdui("sdui-table-unpin");
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        pin_button(
            frame,
            column,
            &pin_start,
            "start",
            current == Some(ColumnFixed::Start),
            s,
        );
        pin_button(
            frame,
            column,
            &pin_end,
            "end",
            current == Some(ColumnFixed::End),
            s,
        );
        pin_button(frame, column, &unpin, "none", current.is_none(), s);
    });
    sink.render(crate::view! {
        <div class="kxed-table-column-pin">{&body}</div>
    });
}

fn pin_button(
    frame: &Frame<'_>,
    column: &Column,
    label: &str,
    side: &str,
    active: bool,
    sink: &mut RenderSink<'_>,
) {
    let params = json!([column.name, side]);
    let attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .data("kxed-size", "sm")
        .data("pin-action", side)
        .attr("type", "button")
        .aria("pressed", if active { "true" } else { "false" })
        .aria(
            "label",
            format!("{label}: {}", column.header_label(&frame.ctx)),
        )
        .data("livecell-click", frame.state.pin_column_action())
        .data("livecell-params", params.to_string());
    sink.render(crate::view! {
        <button ..&attrs>{label}</button>
    });
}
