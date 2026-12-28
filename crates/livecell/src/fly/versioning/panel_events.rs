//! `VersionHistoryPanel` 的事件分发与只读浏览操作（预览、返回当前、A/B 对比、交换方向、仅看差异、Unified/Split 切换、分页加载）。

use super::contract::VersionId;
use super::panel::{
    ACTION_VERSION_CANCEL_ROLLBACK, ACTION_VERSION_COMPARE_CURRENT,
    ACTION_VERSION_CONFIRM_ROLLBACK, ACTION_VERSION_LOAD_MORE, ACTION_VERSION_OPEN_ROLLBACK,
    ACTION_VERSION_PREVIEW, ACTION_VERSION_PUBLISH, ACTION_VERSION_REFRESH,
    ACTION_VERSION_RETURN_CURRENT, ACTION_VERSION_SELECT_COMPARE, ACTION_VERSION_SET_DIFF_MODE,
    ACTION_VERSION_SWAP_COMPARE, ACTION_VERSION_TOGGLE_ONLY_CHANGES, VersionHistoryPanel,
    VersionPanelView,
};
use super::panel_mutations::{
    confirm_rollback, notify_denied, open_rollback_confirm, publish_version, refresh_permissions,
};
use super::source::VersionHistorySource;
use crate::sdui::versioning::DiffViewMode;
use crate::sdui::{ComponentEvent, ComponentOperation, EventCtx, LiveResult};
use serde_json::Value;

pub(super) async fn handle_panel_event<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    event: &ComponentEvent,
    ctx: &mut EventCtx<'_>,
) -> LiveResult<bool> {
    match &event.operation {
        ComponentOperation::Update { value } => {
            handle_field_update(panel, &event.target, value, ctx).await
        }
        ComponentOperation::Call { params, .. } => {
            handle_call(panel, &event.target, params, ctx).await
        }
    }
}

async fn handle_field_update<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    target: &str,
    value: &Value,
    ctx: &mut EventCtx<'_>,
) -> LiveResult<bool> {
    let Some(path) = target.strip_prefix("field:") else {
        return Ok(false);
    };
    let text = value.as_str().unwrap_or_default().to_owned();
    if path == panel.rollback_reason_field() {
        if let Some(confirm) = &mut panel.rollback_confirm {
            confirm.reason = text;
            if !confirm.reason.trim().is_empty() && !confirm.conflict {
                confirm.error = None;
            }
        }
        return Ok(true);
    }
    if path == panel.base_field() {
        let new_base = VersionId::new(text);
        let current_target = match &panel.view {
            VersionPanelView::Compare { target, .. } => target.clone(),
            _ => panel
                .current_version
                .clone()
                .unwrap_or_else(|| new_base.clone()),
        };
        load_compare(panel, new_base, current_target, ctx).await;
        return Ok(true);
    }
    if path == panel.target_field() {
        let new_target = VersionId::new(text);
        let current_base = match &panel.view {
            VersionPanelView::Compare { base, .. } => base.clone(),
            _ => panel
                .versions
                .get(1)
                .map(|v| v.id.clone())
                .unwrap_or_else(|| new_target.clone()),
        };
        load_compare(panel, current_base, new_target, ctx).await;
        return Ok(true);
    }
    Ok(false)
}

async fn handle_call<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    target: &str,
    params: &[Value],
    ctx: &mut EventCtx<'_>,
) -> LiveResult<bool> {
    match target {
        ACTION_VERSION_PREVIEW => {
            if let Some(version_id) = first_version_id(params) {
                load_preview(panel, version_id, ctx).await;
            }
            Ok(true)
        }
        ACTION_VERSION_RETURN_CURRENT => {
            panel.preview_snapshot = None;
            panel.compare_diff = None;
            panel.rollback_confirm = None;
            panel.view = VersionPanelView::Timeline;
            Ok(true)
        }
        ACTION_VERSION_COMPARE_CURRENT => {
            if let Some(base) = first_version_id(params) {
                let target = panel
                    .current_version
                    .clone()
                    .unwrap_or_else(|| base.clone());
                load_compare(panel, base, target, ctx).await;
            }
            Ok(true)
        }
        ACTION_VERSION_SELECT_COMPARE => {
            if let Some(id) = first_version_id(params) {
                toggle_compare_selection(panel, id, ctx).await;
            }
            Ok(true)
        }
        ACTION_VERSION_SWAP_COMPARE => {
            if let VersionPanelView::Compare { base, target } = panel.view.clone() {
                load_compare(panel, target, base, ctx).await;
            }
            Ok(true)
        }
        ACTION_VERSION_TOGGLE_ONLY_CHANGES => {
            panel.only_changes = !panel.only_changes;
            Ok(true)
        }
        ACTION_VERSION_SET_DIFF_MODE => {
            if let Some(mode) = params
                .first()
                .and_then(Value::as_str)
                .and_then(DiffViewMode::parse_token)
            {
                panel.diff_mode = mode;
            }
            Ok(true)
        }
        ACTION_VERSION_LOAD_MORE => {
            load_more(panel, ctx).await;
            Ok(true)
        }
        ACTION_VERSION_OPEN_ROLLBACK => {
            if let Some(version_id) = first_version_id(params) {
                open_rollback_confirm(panel, version_id, ctx).await;
            }
            Ok(true)
        }
        ACTION_VERSION_CANCEL_ROLLBACK => {
            panel.rollback_confirm = None;
            Ok(true)
        }
        ACTION_VERSION_CONFIRM_ROLLBACK => {
            confirm_rollback(panel, ctx).await;
            Ok(true)
        }
        ACTION_VERSION_PUBLISH => {
            if let Some(version_id) = first_version_id(params) {
                publish_version(panel, version_id, ctx).await;
            }
            Ok(true)
        }
        ACTION_VERSION_REFRESH => {
            panel.rollback_confirm = None;
            panel.reload_list(ctx.viewer()).await;
            Ok(true)
        }
        _ => Ok(false),
    }
}

async fn load_preview<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    version_id: VersionId,
    ctx: &mut EventCtx<'_>,
) {
    if !refresh_permissions(panel, ctx).await {
        notify_denied(ctx);
        return;
    }
    if !panel.permissions.can_view() {
        panel.clear_cached_views();
        notify_denied(ctx);
        return;
    }
    match panel
        .source
        .snapshot(ctx.viewer(), &panel.resource_id, &version_id)
        .await
    {
        Ok(snapshot) => {
            panel.current_version = Some(snapshot.current_version.clone());
            panel.preview_snapshot = Some(snapshot);
            panel.compare_diff = None;
            panel.view = VersionPanelView::Preview(version_id);
        }
        Err(err) => ctx.notify(err.level(), err.localized_message(ctx)),
    }
}

async fn load_compare<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    base: VersionId,
    target: VersionId,
    ctx: &mut EventCtx<'_>,
) {
    if !refresh_permissions(panel, ctx).await {
        notify_denied(ctx);
        return;
    }
    if !panel.permissions.can_view() {
        panel.clear_cached_views();
        notify_denied(ctx);
        return;
    }
    if !panel.permissions.can_compare() {
        panel.compare_diff = None;
        panel.compare_selection.clear();
        if matches!(panel.view, VersionPanelView::Compare { .. }) {
            panel.view = VersionPanelView::Timeline;
        }
        notify_denied(ctx);
        return;
    }
    match panel
        .source
        .diff(ctx.viewer(), &panel.resource_id, &base, &target)
        .await
    {
        Ok(diff) => {
            panel.compare_diff = Some(diff);
            panel.preview_snapshot = None;
            panel.compare_selection = vec![base.clone(), target.clone()];
            panel.view = VersionPanelView::Compare { base, target };
        }
        Err(err) => ctx.notify(err.level(), err.localized_message(ctx)),
    }
}

async fn toggle_compare_selection<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    version_id: VersionId,
    ctx: &mut EventCtx<'_>,
) {
    if let Some(pos) = panel
        .compare_selection
        .iter()
        .position(|id| *id == version_id)
    {
        panel.compare_selection.remove(pos);
        return;
    }
    if panel.compare_selection.len() >= 2 {
        panel.compare_selection.remove(0);
    }
    panel.compare_selection.push(version_id);
    if panel.compare_selection.len() == 2 {
        let base = panel.compare_selection[0].clone();
        let target = panel.compare_selection[1].clone();
        load_compare(panel, base, target, ctx).await;
    }
}

async fn load_more<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    ctx: &mut EventCtx<'_>,
) {
    if !refresh_permissions(panel, ctx).await {
        notify_denied(ctx);
        return;
    }
    if !panel.permissions.can_view() {
        panel.clear_cached_views();
        notify_denied(ctx);
        return;
    }
    let Some(cursor) = panel.next_cursor.clone() else {
        return;
    };
    match panel
        .source
        .list_versions(
            ctx.viewer(),
            &panel.resource_id,
            Some(&cursor),
            panel.page_size,
        )
        .await
    {
        Ok(page) => {
            panel.versions.extend(page.items);
            panel.next_cursor = page.next_cursor;
        }
        Err(err) => ctx.notify(err.level(), err.localized_message(ctx)),
    }
}

fn first_version_id(params: &[Value]) -> Option<VersionId> {
    params
        .first()
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(VersionId::new)
}
