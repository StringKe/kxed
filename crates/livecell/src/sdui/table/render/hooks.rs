//! Table 渲染钩子辅助：将 `Frame` 映射为 `HookPayload::Table` 并在各挂载点零开销求值。

use super::Frame;
use crate::hooks::{HookPayload, TableHook};
use crate::sdui::action_bar::ACTION_BAR_ACTIONS;
use crate::sdui::table::TableState;
use crate::sdui::{render_with_assets, RenderSink};

pub(super) fn has_active_filters(state: &TableState) -> bool {
    let query = state.query();
    !query.search().trim().is_empty()
        || query
            .column_searches()
            .values()
            .any(|term| !term.trim().is_empty())
        || !query.filters().is_empty()
}

pub(super) fn payload<'a>(frame: &'a Frame<'a>) -> HookPayload<'a> {
    let id = frame.state.table();
    HookPayload::Table {
        table_id: (!id.is_empty()).then_some(id),
        total_rows: frame
            .state
            .total_records()
            .and_then(|count| usize::try_from(count).ok()),
        selected_count: frame.selected.len(),
        has_active_filters: has_active_filters(frame.state),
    }
}

pub(super) fn render(frame: &Frame<'_>, slot: TableHook, sink: &mut RenderSink<'_>) -> bool {
    let Some(render_ctx) = frame.ctx.render_ctx() else {
        return false;
    };
    render_ctx.render_hook_to(slot, payload(frame), sink)
}

/// 将 `SelectionBarActionsBefore` / `SelectionBarActionsAfter` 精准注入 `.kxed-action-bar-actions` 前后；
/// 若未配置批量动作，则注入到批量操作条容器闭合标签之前。无 hook 时零分配直写 `sink`。
pub(super) fn inject_selection_bar_hooks(
    frame: &Frame<'_>,
    render_bar: impl FnOnce(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let Some(render_ctx) = frame.ctx.render_ctx() else {
        render_bar(sink);
        return;
    };
    let (before_str, before_assets) =
        render_ctx.render_hook_string(TableHook::SelectionBarActionsBefore, payload(frame));
    let (after_str, after_assets) =
        render_ctx.render_hook_string(TableHook::SelectionBarActionsAfter, payload(frame));
    if before_str.is_empty()
        && before_assets.is_empty()
        && after_str.is_empty()
        && after_assets.is_empty()
    {
        render_bar(sink);
        return;
    }
    let (raw, bar_assets) = render_with_assets(render_bar);
    sink.assets.extend_assets(&bar_assets);
    sink.assets.extend_assets(&before_assets);
    sink.assets.extend_assets(&after_assets);
    let actions_marker = format!("<div class=\"{}\"", ACTION_BAR_ACTIONS.default_classes());
    let close_index = raw.rfind("</div>");
    match (raw.find(&actions_marker), close_index) {
        (Some(actions_start), Some(end)) if actions_start < end => {
            sink.buf.push_raw(&raw[..actions_start]);
            sink.buf.push_raw(&before_str);
            sink.buf.push_raw(&raw[actions_start..end]);
            sink.buf.push_raw(&after_str);
            sink.buf.push_raw(&raw[end..]);
        }
        (_, Some(end)) => {
            sink.buf.push_raw(&raw[..end]);
            sink.buf.push_raw(&before_str);
            sink.buf.push_raw(&after_str);
            sink.buf.push_raw(&raw[end..]);
        }
        _ => {
            sink.buf.push_raw(&raw);
            sink.buf.push_raw(&before_str);
            sink.buf.push_raw(&after_str);
        }
    }
}
