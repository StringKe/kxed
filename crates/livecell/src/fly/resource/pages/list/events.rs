//! 列表页的写事件：Resource 动作与行内删除；回收站的恢复在 `trash`。

use super::ListPage;
use crate::fly::i18n;
use crate::fly::resource::access::authorize;
use crate::fly::resource::actions::ActionOutcome;
use crate::fly::resource::denied;
use crate::fly::resource::feedback::notify_error;
use crate::fly::resource::{
    ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation, ACTION_DELETE,
    ACTION_DISMISS_SECRET,
};
use crate::sdui::{
    cell_text, ClosureCtx, ComponentEvent, ComponentOperation, EventCtx, LiveError, LiveResult,
    RenderOperation, Viewer,
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

impl<R: ResourceContract> ListPage<R> {
    pub(super) fn take_revealed_secret(&mut self, viewer: &Viewer) {
        if let Some(secret) = self
            .resource
            .secret_reveal()
            .and_then(|store| store.take(viewer))
        {
            self.revealed_secret = Some(secret);
        }
    }

    /// 写入之后重新取数。删光或审批清空末页时表格回到上一页，地址随之改写，同时刷新标签角标计数。
    /// 标签取不到时沿用旧标签并通知，列表本身照常刷新。
    pub(super) async fn reload(&mut self, ctx: &mut EventCtx<'_>) {
        if let Err(error) = self.init_tabs(ctx.viewer()).await {
            notify_error(ctx, &error);
        }
        self.table.load().await;
        if !self.table.matches_location() {
            self.table.sync_url(ctx);
        }
        self.refresh_header_widgets(ctx.viewer()).await;
    }

    /// 清掉当前选择和重挂会回放的字段值。没有勾选过时不在快照里新增字段。
    pub(super) fn clear_bulk_selection(&mut self, ctx: &mut EventCtx<'_>) {
        self.table.clear_selection();
        let path = self.table.selected_path();
        if crate::store::get_path(ctx.field_store(), &path).is_some() {
            ctx.write_field(path, Value::Array(Vec::new()));
        }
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
        let outcome = match authorize(
            self.resource.as_ref(),
            ctx.viewer(),
            Some(&id),
            ResourceOperation::Delete,
        )
        .await
        {
            Ok(_) => self.resource.delete(ctx.viewer(), &id).await,
            Err(error) => Err(error),
        };
        match outcome {
            Ok(()) => {
                self.reload(ctx).await;
                let resource = R::localized_label(&ctx).into();
                let deleted = i18n::text(&ctx, "fly-deleted", &[("resource", resource)]);
                ctx.notify("success", deleted);
            }
            Err(error) => {
                notify_error(ctx, &error);
                denied::report::<R>(&error, "delete", [id.to_string()]).await;
            }
        }
        true
    }

    pub(super) async fn action(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if matches!(event.operation, ComponentOperation::Call { .. })
            && event.target == ACTION_DISMISS_SECRET
        {
            self.revealed_secret = None;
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
                    self.clear_bulk_selection(ctx);
                    self.take_revealed_secret(ctx.viewer());
                }
                ActionOutcome::BulkCallFailed => {
                    self.reload(ctx).await;
                    self.clear_bulk_selection(ctx);
                }
                ActionOutcome::NoReload => {}
            }
            return Ok(());
        }
        match &event.operation {
            ComponentOperation::Call { params, .. }
                if event.target == ACTION_DELETE && self.delete(params, ctx).await =>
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

    async fn inline_edit(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) {
        let errors = BTreeMap::new();
        let state = Value::Object(Map::new());
        let schema_ctx =
            ClosureCtx::for_render(&errors, &state, ctx.viewer(), RenderOperation::Event, false)
                .with_language(ctx.locale(), ctx.catalog());
        let Some(edit) = self
            .resource
            .table_for(&self.table)
            .edit(&schema_ctx, event)
        else {
            self.reload(ctx).await;
            notify_error(ctx, &ResourceError::operation(ResourceErrorKind::Invalid));
            return;
        };
        let Some(id) = edit
            .key
            .parse::<R::Id>()
            .ok()
            .filter(|id| id.to_string() == edit.key)
        else {
            self.reload(ctx).await;
            notify_error(ctx, &ResourceError::operation(ResourceErrorKind::Invalid));
            return;
        };
        if let Err(error) = authorize(
            self.resource.as_ref(),
            ctx.viewer(),
            Some(&id),
            ResourceOperation::Update,
        )
        .await
        {
            self.reload(ctx).await;
            notify_error(ctx, &error);
            denied::report::<R>(&error, "update", [edit.key]).await;
            return;
        }
        let mut candidate = self
            .table
            .find_record(&edit.key)
            .map(|record| record.value().clone())
            .unwrap_or_else(|| Value::Object(Map::new()));
        crate::sdui::schema::dehydrate::set_path(&mut candidate, &edit.column, edit.value.clone());
        let field_errors =
            R::validator().run_localized(&candidate, ctx.viewer(), RenderOperation::Event, &*ctx);
        if let Some(message) = field_errors
            .get(&edit.column)
            .and_then(|messages| messages.first())
        {
            self.reload(ctx).await;
            notify_error(ctx, &ResourceError::invalid(message.clone()));
            return;
        }
        let in_form = R::form()
            .field_names()
            .iter()
            .any(|name| name == &edit.column);
        let dehydrated = R::dehydrator().apply_as(&candidate, ctx.viewer(), RenderOperation::Event);
        let value = match crate::store::get_path(&dehydrated, &edit.column).cloned() {
            Some(value) => value,
            None if !in_form => edit.value,
            None => {
                self.reload(ctx).await;
                notify_error(ctx, &ResourceError::operation(ResourceErrorKind::Denied));
                denied::refused::<R>("update", [edit.key]).await;
                return;
            }
        };
        let mut patch = Value::Object(Map::new());
        crate::sdui::schema::dehydrate::set_path(&mut patch, &edit.column, value);
        if let Some(version_field) = R::version_field() {
            // 版本化资源必须使用列表加载时记录的行级版本基线，绝不在编辑期现查 find() 覆盖并发修改。
            let Some(version) = self
                .table
                .find_record(&edit.key)
                .and_then(|record| record.value().get(version_field))
                .filter(|value| !value.is_null())
                .cloned()
            else {
                self.reload(ctx).await;
                notify_error(ctx, &ResourceError::version_conflict());
                return;
            };
            if let Value::Object(map) = &mut patch {
                map.insert(version_field.to_owned(), version);
            }
        }
        let outcome = self.resource.update(ctx.viewer(), &id, &patch).await;
        self.reload(ctx).await;
        match outcome {
            Ok(()) => {
                let resource = R::localized_label(&ctx).into();
                let saved = i18n::text(&ctx, "fly-saved", &[("resource", resource)]);
                ctx.notify("success", saved);
            }
            Err(error) => {
                notify_error(ctx, &error);
                denied::report::<R>(&error, "update", [id.to_string()]).await;
            }
        }
    }
}
