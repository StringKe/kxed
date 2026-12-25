//! `VersionHistoryPanel` 的写操作处理器：包含服务端实时权限复核、回滚影响预览、必填变更原因校验、乐观锁冲突处理与发布切版。

use super::contract::{PublishRequest, RollbackRequest, VersionId};
use super::panel::{RollbackConfirmState, VersionHistoryPanel, VersionPanelView};
use super::source::VersionHistorySource;
use crate::fly::ResourceErrorKind;
use crate::fly::i18n;
use crate::sdui::{EventCtx, MessageArg};

pub(super) async fn refresh_permissions<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    ctx: &mut EventCtx<'_>,
) -> bool {
    match panel
        .source
        .permissions(ctx.viewer(), &panel.resource_id)
        .await
    {
        Ok(perms) => {
            panel.permissions = perms;
            true
        }
        Err(err) => {
            ctx.notify(err.level(), err.localized_message(ctx));
            false
        }
    }
}

pub(super) async fn open_rollback_confirm<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    target_id: VersionId,
    ctx: &mut EventCtx<'_>,
) {
    if !refresh_permissions(panel, ctx).await || !panel.permissions.can_rollback() {
        notify_denied(ctx);
        return;
    }
    let Some(target) = panel
        .versions
        .iter()
        .find(|item| item.id == target_id)
        .cloned()
    else {
        return;
    };
    let expected_version = panel
        .current_version
        .clone()
        .unwrap_or_else(|| target.id.clone());
    let impact_diff = if panel.permissions.can_compare() {
        panel
            .source
            .diff(
                ctx.viewer(),
                &panel.resource_id,
                &expected_version,
                &target.id,
            )
            .await
            .ok()
    } else {
        None
    };
    panel.rollback_confirm = Some(RollbackConfirmState {
        target,
        expected_version,
        impact_diff,
        reason: String::new(),
        error: None,
        conflict: false,
    });
}

pub(super) async fn confirm_rollback<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    ctx: &mut EventCtx<'_>,
) {
    if !refresh_permissions(panel, ctx).await || !panel.permissions.can_rollback() {
        panel.rollback_confirm = None;
        notify_denied(ctx);
        return;
    }
    let Some(confirm) = panel.rollback_confirm.clone() else {
        return;
    };
    let trimmed = confirm.reason.trim().to_owned();
    if panel.require_rollback_reason && trimmed.is_empty() {
        if let Some(state) = &mut panel.rollback_confirm {
            state.error = Some(i18n::text(
                ctx,
                "fly-versioning-rollback-reason-required",
                &[],
            ));
        }
        return;
    }
    let request = RollbackRequest {
        target_version: confirm.target.id.clone(),
        expected_version: confirm.expected_version.clone(),
        reason: (!trimmed.is_empty()).then_some(trimmed),
    };
    match panel
        .source
        .rollback(ctx.viewer(), &panel.resource_id, request)
        .await
    {
        Ok(outcome) => {
            panel.rollback_confirm = None;
            panel.preview_snapshot = None;
            panel.compare_diff = None;
            panel.view = VersionPanelView::Timeline;
            panel.reload_list(ctx.viewer()).await;
            let notice = i18n::text(
                ctx,
                "fly-versioning-rollback-success",
                &[
                    ("restored", MessageArg::from(confirm.target.version_label)),
                    (
                        "current",
                        MessageArg::from(outcome.new_version.version_label),
                    ),
                ],
            );
            ctx.notify("success", notice);
        }
        Err(err) if err.kind() == ResourceErrorKind::Conflict => {
            let message = i18n::text(ctx, "fly-versioning-rollback-conflict", &[]);
            if let Some(state) = &mut panel.rollback_confirm {
                state.conflict = true;
                state.error = Some(message.clone());
            }
            ctx.notify("warning", message);
        }
        Err(err) => {
            let message = err.localized_message(ctx);
            if err.kind() == ResourceErrorKind::Denied {
                panel.rollback_confirm = None;
            } else if let Some(state) = &mut panel.rollback_confirm {
                state.error = Some(message.clone());
            }
            ctx.notify(err.level(), message);
        }
    }
}

pub(super) async fn publish_version<S: VersionHistorySource>(
    panel: &mut VersionHistoryPanel<S>,
    target_id: VersionId,
    ctx: &mut EventCtx<'_>,
) {
    if !refresh_permissions(panel, ctx).await || !panel.permissions.can_publish() {
        notify_denied(ctx);
        return;
    }
    let expected_version = panel
        .current_version
        .clone()
        .unwrap_or_else(|| target_id.clone());
    let request = PublishRequest {
        target_version: target_id,
        expected_version,
        reason: None,
    };
    match panel
        .source
        .publish(ctx.viewer(), &panel.resource_id, request)
        .await
    {
        Ok(published) => {
            panel.reload_list(ctx.viewer()).await;
            let notice = i18n::text(
                ctx,
                "fly-versioning-publish-success",
                &[("version", MessageArg::from(published.version_label))],
            );
            ctx.notify("success", notice);
        }
        Err(err) => ctx.notify(err.level(), err.localized_message(ctx)),
    }
}

pub(super) fn notify_denied(ctx: &mut EventCtx<'_>) {
    let message = i18n::text(ctx, "fly-versioning-denied", &[]);
    ctx.notify("warning", message);
}
