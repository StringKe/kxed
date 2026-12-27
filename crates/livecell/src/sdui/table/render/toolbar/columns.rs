//! 列管理面板中的运行时固定列控件：支持把任意列固定到左侧、右侧或取消固定，触发 `$table.<表>.pin_column` 并同步进 URL。

use super::super::Frame;
use super::settings::setting_icon;
use crate::sdui::schema::Color;
use crate::sdui::table::column::{Column, ColumnFixed};
use crate::sdui::{RenderSink, SchemaComponent, icons};
use serde_json::json;

/// 渲染单列的「固定左侧 / 固定右侧 / 取消固定」按钮组。
pub(super) fn pin_controls(frame: &Frame<'_>, column: &Column, sink: &mut RenderSink<'_>) {
    let current = frame.effective_pin(column);
    let pin_start = frame.ctx.sdui("sdui-table-pin-left");
    let pin_end = frame.ctx.sdui("sdui-table-pin-right");
    let unpin = frame.ctx.sdui("sdui-table-unpin");
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        let start = current == Some(ColumnFixed::Start);
        let end = current == Some(ColumnFixed::End);
        pin_button(frame, column, &pin_start, "start", Some(start), s);
        pin_button(frame, column, &pin_end, "end", Some(end), s);
        pin_button(frame, column, &unpin, "none", None, s);
    });
    sink.render(crate::view! {
        <div class="kxed-table-column-pin kxed-button-group">{&body}</div>
    });
}

/// `pressed` 为 `Some` 的是固定方式键：生效的画成 light 主色并 `aria-pressed`，组里一眼看出当前固定方式。
/// 取消固定（`None`）是动作不是状态，列未固定时禁用，不高亮。
fn pin_button(
    frame: &Frame<'_>,
    column: &Column,
    label: &str,
    side: &str,
    pressed: Option<bool>,
    sink: &mut RenderSink<'_>,
) {
    let icon = match side {
        "start" => icons::arrow_left_to_line(),
        "end" => icons::arrow_right_to_line(),
        _ => icons::pin_off(),
    };
    let mut button = setting_icon(frame, column, label, icon)
        .tooltip(label.to_owned())
        .extra_attribute("data-pin-action", side.to_owned())
        .action(frame.state.pin_column_action())
        .arguments(vec![json!(column.name), json!(side)]);
    match pressed {
        Some(true) => {
            button = button
                .light()
                .color(Color::Primary)
                .extra_attribute("aria-pressed", "true".to_owned());
        }
        Some(false) => button = button.extra_attribute("aria-pressed", "false".to_owned()),
        None if frame.effective_pin(column).is_none() => button = button.disabled(),
        None => {}
    }
    button.render_schema(&frame.ctx.without_position(), sink);
}
