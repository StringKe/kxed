//! 选中非空时的批量操作条。全选按钮与表头一样发意图 `{"$page": true}`，范围是当前页已取回的行。

use super::{Frame, hooks};
use crate::sdui::action_bar::{ActionBar, ActionBarTexts};
use crate::sdui::i18n::number_arg;
use crate::sdui::schema::Closure;
use crate::sdui::table::query::MAX_PER_PAGE;
use crate::sdui::table::state::SELECT_PAGE;
use crate::sdui::{RenderSink, SchemaComponent};
use serde_json::json;

/// `floating` 区分两个挂载点：内联条在表格上方，浮动条在表格之后。
pub(super) fn render(frame: &Frame<'_>, floating: bool, sink: &mut RenderSink<'_>) {
    let rows = &frame.table.rows;
    if rows.action_bar.is_floating() != floating
        || (!rows.selectable && rows.bulk_actions.is_none())
    {
        return;
    }
    let key = format!("table-action-bar:{}", frame.state.table());
    if frame.selected.is_empty() {
        sink.render(crate::view! {
            <div class="kxed-table-action-bar-slot" data-livecell-key={&key}></div>
        });
        return;
    }
    let texts = ActionBarTexts {
        label: rows.action_bar_label.clone(),
        selected: rows.selected_count_label.clone(),
        clear: rows.clear_selection_label.clone(),
        select_all: rows.select_all_label.clone().unwrap_or_else(|| {
            Closure::new(|ctx| {
                ctx.sdui_with(
                    "sdui-table-select-page-count",
                    &[("count", number_arg(ctx.get("available")))],
                )
            })
        }),
    };
    // 选中集合最多 MAX_PER_PAGE 条，可选总数取同一上限，已选满时全选按钮才会隐藏。
    let available = frame.loaded_count.min(MAX_PER_PAGE as usize);
    let target = if frame.selected_target.is_empty() {
        frame.state.selected_target()
    } else {
        frame.selected_target.clone()
    };
    let bar = ActionBar::make(target, frame.selected.clone())
        .select_all(json!({ SELECT_PAGE: true }), available)
        .position(rows.action_bar)
        .without_close_button_if(rows.action_bar_without_close_button.get(&frame.ctx))
        .close_on_escape_if(rows.action_bar_close_on_escape.get(&frame.ctx))
        .around_actions(hooks::selection_bar_actions(frame, sink))
        .texts(texts)
        .with_actions(rows.bulk_actions.clone());
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| bar.render_schema(&frame.ctx, s));
    sink.render(crate::view! {
        <div class="kxed-table-action-bar-slot" data-livecell-key={&key}>{&body}</div>
    });
}
