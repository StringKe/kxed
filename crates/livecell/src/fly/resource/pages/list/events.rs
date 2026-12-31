//! 列表页的写事件：Resource 动作与行内删除；回收站的恢复在 `trash`。

use super::inline::{admit_live_procedure, event_schema_ctx, parse_id};
use super::{ListPage, auth, runner_of};
use crate::fly::i18n;
use crate::fly::resource::access::{authorize, authorize_bounded};
use crate::fly::resource::actions::ActionOutcome;
use crate::fly::resource::feedback::{delete_refused, notify_error};
use crate::fly::resource::{ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation};
use crate::fly::resource::{audit, denied};
use crate::sdui::table::FilterOptionsCtx;
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, LiveError, LiveResult, MountCtx, Viewer,
    cell_text,
};
use serde_json::Value;
use std::collections::BTreeSet;

impl<R: ResourceContract> ListPage<R> {
    pub(super) async fn load_mounted_list(&mut self, ctx: &mut MountCtx<'_>) {
        let viewer = ctx.viewer();
        let runner = runner_of(ctx.procedures());
        let table_def = self.resource.table_for(&self.table);
        let query = self.table.source_query();
        let missing_filter_ref = self.table.has_missing_filter_ref();
        let resource = self.resource.as_ref();
        let language = &self.language;
        let trash = self.trash;
        let access = &self.access;
        let table = &mut self.table;
        let actions = &mut self.actions;
        let row_access = &mut self.row_access;
        let inline_grants = &mut self.inline_grants;
        let header_widgets = &mut self.header_widgets;
        let load_and_auth = async {
            table.load().await;
            auth::authorize_loaded_rows(
                resource,
                table,
                actions,
                row_access,
                inline_grants,
                access,
                trash,
                viewer,
                runner,
            )
            .await
        };
        let mut filter_options = serde_json::Map::new();
        let input = FilterOptionsCtx {
            viewer,
            query: &query,
            language,
        };
        let load_filters = table_def.load_async_filter_options(input, None, &mut filter_options);
        let load_widgets = async {
            if trash || missing_filter_ref {
                header_widgets.clear();
            } else {
                header_widgets.refresh(resource, viewer, &query).await;
            }
        };
        let (rows_res, filters_res, ()) = tokio::join!(load_and_auth, load_filters, load_widgets);
        match rows_res.and(filters_res) {
            Ok(()) => {
                self.filter_options = filter_options;
                self.last_filter_options_query = Some(query);
                self.take_revealed_secret(viewer);
                self.take_mounted_feedback(viewer);
            }
            Err(error) => {
                self.clear_pending_feedback(viewer);
                self.reject(error);
            }
        }
    }

    pub(super) fn take_revealed_secret(&mut self, viewer: &Viewer) {
        if let Some(secret) = self
            .resource
            .secret_reveal()
            .and_then(|store| store.take(viewer))
        {
            self.revealed_secret = Some(secret);
        }
    }

    pub(super) fn take_mounted_feedback(&mut self, viewer: &Viewer) {
        let action = self.dismiss_feedback_action();
        self.feedback
            .replace_taken(self.resource.feedback(), viewer, &action);
    }

    pub(super) fn take_operation_feedback(&mut self, viewer: &Viewer) -> bool {
        let action = self.dismiss_feedback_action();
        self.feedback
            .replace_taken(self.resource.feedback(), viewer, &action)
    }

    pub(super) fn clear_pending_feedback(&self, viewer: &Viewer) {
        if let Some(store) = self.resource.feedback() {
            store.clear(viewer);
        }
    }

    pub(super) fn dismiss_feedback_event(&mut self, event: &ComponentEvent) -> bool {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return false;
        };
        if event.target != self.dismiss_feedback_action() {
            return false;
        }
        self.feedback.dismiss(params);
        true
    }

    /// 写入之后重新取数。删光或审批清空末页时表格回到上一页，地址随之改写，同时刷新标签角标计数。
    /// 标签取不到时沿用旧标签并通知，列表本身照常刷新。
    pub(super) async fn reload(&mut self, ctx: &mut EventCtx<'_>) {
        if let Err(error) = self.init_tabs(ctx.viewer()).await {
            notify_error(ctx, &error);
        }
        self.table.load().await;
        if !self.table.matches_location() {
            self.sync_list_url(ctx);
        }
        self.refresh_header_widgets(ctx.viewer()).await;
    }

    /// 删除一条记录，成功后重新取数。id 解析不出来时按未知事件报错，表明按钮参数与 `key_field` 不一致。
    async fn delete(&mut self, params: &[Value], ctx: &mut EventCtx<'_>) -> bool {
        let raw = params.first().map(|value| cell_text(Some(value)));
        let Some(id) = raw.and_then(|raw| raw.parse::<R::Id>().ok()) else {
            return false;
        };
        if !self.row_delete || !self.resource.supports_delete() {
            let denied = i18n::text(&ctx, "fly-operation-denied", &[]);
            ctx.notify("warning", denied);
            denied::refused::<R>("delete", [id.to_string()]).await;
            return true;
        }
        let mut key = None;
        let outcome = match authorize(
            self.resource.as_ref(),
            ctx.viewer(),
            Some(&id),
            ResourceOperation::Delete,
        )
        .await
        {
            Ok(_) => {
                // 授权没过时这一行随后收回删除动作，弹窗不再存在，只有这里的失败才写进弹窗。
                key = Some(self.delete_confirm_key(&id.to_string()));
                self.resource.delete(ctx.viewer(), &id).await
            }
            Err(error) => Err(error),
        };
        match outcome {
            Ok(()) => {
                audit::record_mutation::<R>(ctx.viewer(), "delete", [id.to_string()], &Value::Null)
                    .await;
                self.reload(ctx).await;
                self.note_mutation_reloaded();
                if !self.take_operation_feedback(ctx.viewer()) {
                    let resource = R::localized_label(&ctx).into();
                    let deleted = i18n::text(&ctx, "fly-deleted", &[("resource", resource)]);
                    ctx.notify("success", deleted);
                }
            }
            Err(error) => {
                self.clear_pending_feedback(ctx.viewer());
                if !key.is_some_and(|key| delete_refused(ctx, &key, &error)) {
                    notify_error(ctx, &error);
                }
                denied::report::<R>(&error, "delete", [id.to_string()]).await;
            }
        }
        true
    }

    /// 不是行内编辑的字段回写（例如抽屉开合）既不改行也不触发动作，`action` 对它什么都不做，事件之后不必重新授权行。
    pub(super) fn passive_update(&self, event: &ComponentEvent) -> bool {
        matches!(event.operation, ComponentOperation::Update { .. })
            && !self.trash
            && !self.has_transfer_action(event)
            && self.table.parse_edit(event).is_none()
    }

    pub(super) async fn action(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if matches!(event.operation, ComponentOperation::Call { .. })
            && event.target == crate::fly::resource::ACTION_DISMISS_SECRET
        {
            self.revealed_secret = None;
            return Ok(());
        }
        if matches!(event.operation, ComponentOperation::Call { .. })
            && event.target == crate::fly::resource::ACTION_REFRESH_RELATION
        {
            self.reload(ctx).await;
            return Ok(());
        }
        if let ComponentOperation::Call { params, .. } = &event.operation
            && event.target == crate::fly::resource::ACTION_SYNC_EMBEDDED_QUERY
        {
            if let Some(query) = params.first().and_then(Value::as_str) {
                self.table.set_location_query(query);
            }
            return Ok(());
        }
        if self.trash {
            return self.trash_event(event, ctx).await;
        }
        if self.has_transfer_action(event) {
            return self.transfer(&event.target, ctx).await;
        }
        if self.table.parse_edit(event).is_some() {
            self.inline_edit(event, ctx).await;
            return Ok(());
        }
        if matches!(event.operation, ComponentOperation::Call { .. })
            && event.target == self.table.reorder_action()
        {
            self.reorder(event, ctx).await;
            return Ok(());
        }
        let selection = self.table.selection(ctx.field_store());
        if let Some(outcome) = self
            .actions
            .dispatch_outcome(
                self.resource.as_ref(),
                event,
                ctx,
                Some(selection.as_slice()),
            )
            .await
        {
            match outcome {
                ActionOutcome::Succeeded => {
                    self.reload(ctx).await;
                    self.note_mutation_reloaded();
                    self.table.retain_selection(&[], ctx);
                    self.take_revealed_secret(ctx.viewer());
                    self.take_operation_feedback(ctx.viewer());
                }
                ActionOutcome::BulkCallFailed { failed } => {
                    self.reload(ctx).await;
                    self.note_mutation_reloaded();
                    self.table.retain_selection(&failed, ctx);
                    self.take_operation_feedback(ctx.viewer());
                }
                ActionOutcome::NoReload => {
                    self.clear_pending_feedback(ctx.viewer());
                }
            }
            return Ok(());
        }
        match &event.operation {
            ComponentOperation::Call { params, .. }
                if self.is_delete_target(&event.target) && self.delete(params, ctx).await =>
            {
                Ok(())
            }
            ComponentOperation::Call { .. } => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
            _ => Ok(()),
        }
    }

    async fn reorder(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) {
        let schema_ctx = event_schema_ctx(ctx);
        let table_def = self.resource.table_for(&self.table);
        let Some(reorder) = self.table.reorder(event) else {
            self.reload(ctx).await;
            notify_error(ctx, &ResourceError::operation(ResourceErrorKind::Invalid));
            return;
        };
        if !table_def.is_reorderable(&schema_ctx) {
            self.reload(ctx).await;
            notify_error(ctx, &ResourceError::operation(ResourceErrorKind::Denied));
            denied::refused::<R>("reorder", reorder.keys().to_vec()).await;
            return;
        }
        let keys = reorder.keys();
        let mut unique = BTreeSet::new();
        let mut ids = Vec::with_capacity(keys.len());
        for key in keys {
            let Some(id) = parse_id::<R>(key).filter(|_| unique.insert(key.as_str())) else {
                self.reload(ctx).await;
                notify_error(ctx, &ResourceError::operation(ResourceErrorKind::Invalid));
                return;
            };
            ids.push(id);
        }
        let auth = match R::procedures().and_then(|p| p.reorder_procedure()) {
            Some(proc_name) => admit_live_procedure(ctx, proc_name, keys).await,
            None => authorize_bounded(ids.iter().map(|id| {
                authorize(
                    self.resource.as_ref(),
                    ctx.viewer(),
                    Some(id),
                    ResourceOperation::Update,
                )
            }))
            .await
            .map(drop),
        };
        let outcome = match auth {
            Ok(()) => self.resource.reorder(ctx.viewer(), &ids).await,
            Err(error) => Err(error),
        };
        self.reload(ctx).await;
        match outcome {
            Ok(()) => {
                self.note_mutation_reloaded();
                audit::record_mutation::<R>(
                    ctx.viewer(),
                    "reorder",
                    keys.to_vec(),
                    &serde_json::json!({ "ids": keys }),
                )
                .await;
                if !self.take_operation_feedback(ctx.viewer()) {
                    let notice = i18n::text(&ctx, "fly-reordered", &[]);
                    ctx.notify("success", notice);
                }
            }
            Err(error) => {
                self.clear_pending_feedback(ctx.viewer());
                notify_error(ctx, &error);
                denied::report::<R>(&error, "reorder", keys.to_vec()).await;
            }
        }
    }
}
