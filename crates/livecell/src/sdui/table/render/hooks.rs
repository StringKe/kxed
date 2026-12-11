//! Table 渲染钩子辅助：将 `Frame` 映射为 `HookPayload::Table` 并在各挂载点零开销求值。

use super::Frame;
use crate::hooks::{HookPayload, TableHook};
use crate::sdui::action_bar::ACTION_BAR_ACTIONS;
use crate::sdui::table::TableState;
use crate::sdui::{Assets, Html};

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

pub(super) fn render(frame: &Frame<'_>, slot: TableHook) -> Option<Html> {
    let render_ctx = frame.ctx.render_ctx()?;
    render_ctx.render_hook_html(slot, payload(frame))
}

pub(super) fn wrap_before_after(
    frame: &Frame<'_>,
    before: TableHook,
    content: Html,
    after: TableHook,
) -> Html {
    let before = render(frame, before);
    let after = render(frame, after);
    match (before, after) {
        (None, None) => content,
        (before, after) => Html::fragment(
            before
                .into_iter()
                .chain(std::iter::once(content))
                .chain(after),
        ),
    }
}

/// 将 `SelectionBarActionsBefore` / `SelectionBarActionsAfter` 精准注入 `.kxed-action-bar-actions` 前后；
/// 若未配置批量动作，则注入到批量操作条容器闭合标签之前。无 hook 时零分配原样返回。
pub(super) fn inject_selection_bar_hooks(frame: &Frame<'_>, bar: Html) -> Html {
    let before = render(frame, TableHook::SelectionBarActionsBefore);
    let after = render(frame, TableHook::SelectionBarActionsAfter);
    if before.is_none() && after.is_none() {
        return bar;
    }
    let mut assets = Assets::default();
    assets.extend(bar.assets());
    if let Some(html) = &before {
        assets.extend(html.assets());
    }
    if let Some(html) = &after {
        assets.extend(html.assets());
    }
    let raw = bar.into_string();
    let actions_marker = format!("<div class=\"{}\"", ACTION_BAR_ACTIONS.default_classes());
    let close_index = raw.rfind("</div>");
    let before_str = before.as_ref().map_or("", Html::rendered);
    let after_str = after.as_ref().map_or("", Html::rendered);
    let mut output = String::with_capacity(raw.len() + before_str.len() + after_str.len());
    match (raw.find(&actions_marker), close_index) {
        (Some(actions_start), Some(end)) if actions_start < end => {
            output.push_str(&raw[..actions_start]);
            output.push_str(before_str);
            output.push_str(&raw[actions_start..end]);
            output.push_str(after_str);
            output.push_str(&raw[end..]);
        }
        (_, Some(end)) => {
            output.push_str(&raw[..end]);
            output.push_str(before_str);
            output.push_str(after_str);
            output.push_str(&raw[end..]);
        }
        _ => {
            output.push_str(&raw);
            output.push_str(before_str);
            output.push_str(after_str);
        }
    }
    Html::from_parts(output, assets)
}
