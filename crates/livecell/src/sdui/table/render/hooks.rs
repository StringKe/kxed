//! Table 渲染钩子辅助：将 `Frame` 映射为 `HookPayload::Table` 并在各挂载点零开销求值。

use super::Frame;
use crate::hooks::{HookPayload, TableHook};
use crate::sdui::RenderSink;

pub(super) fn payload<'a>(frame: &'a Frame<'a>) -> HookPayload<'a> {
    let id = frame.state.table();
    HookPayload::Table {
        table_id: (!id.is_empty()).then_some(id),
        total_rows: frame
            .state
            .total_records()
            .and_then(|count| usize::try_from(count).ok()),
        selected_count: frame.selected.len(),
        has_active_filters: frame.state.has_active_filters(),
    }
}

pub(super) fn render(frame: &Frame<'_>, slot: TableHook, sink: &mut RenderSink<'_>) -> bool {
    let Some(render_ctx) = frame.ctx.render_ctx() else {
        return false;
    };
    render_ctx.render_hook_to(slot, payload(frame), sink)
}

/// `SelectionBarActionsBefore` / `SelectionBarActionsAfter` 的内容，由批量操作条放在动作区前后；钩子的资源直接并入 `sink`。
pub(super) fn selection_bar_actions(frame: &Frame<'_>, sink: &mut RenderSink<'_>) -> [String; 2] {
    let Some(render_ctx) = frame.ctx.render_ctx() else {
        return Default::default();
    };
    [
        TableHook::SelectionBarActionsBefore,
        TableHook::SelectionBarActionsAfter,
    ]
    .map(|slot| {
        let (html, assets) = render_ctx.render_hook_string(slot, payload(frame));
        sink.assets.extend_assets(&assets);
        html
    })
}
