//! 列表页的写事件：Resource 动作与行内删除；回收站的恢复在 `trash`。

use super::ListPage;
use crate::fly::i18n;
use crate::fly::resource::access::authorize;
use crate::fly::resource::actions::ActionOutcome;
use crate::fly::resource::feedback::notify_error;
use crate::fly::resource::{ResourceContract, ResourceOperation, ACTION_DELETE};
use crate::sdui::{cell_text, ComponentEvent, ComponentOperation, EventCtx, LiveError, LiveResult};
use serde_json::Value;

impl<R: ResourceContract> ListPage<R> {
    /// 写入之后重新取数。删光末页时表格回到最后一页，地址随之改写，回退与重挂得到的是同一页。
    pub(super) async fn reload(&mut self, ctx: &mut EventCtx<'_>) {
        self.table.load().await;
        if !self.table.matches_location() {
            self.table.sync_url(ctx);
        }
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
        if !self.row_delete {
            let denied = i18n::text(&ctx, "fly-operation-denied", &[]);
            ctx.notify("warning", denied);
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
            Err(error) => notify_error(ctx, &error),
        }
        true
    }

    pub(super) async fn action(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if self.trash {
            return self.trash_event(event, ctx).await;
        }
        if self.has_transfer_action(event) {
            return self.transfer(&event.target, ctx).await;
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
                ActionOutcome::Succeeded | ActionOutcome::BulkCallFailed => {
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
}
