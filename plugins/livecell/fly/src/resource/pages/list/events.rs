//! 列表页的写事件：Resource 动作与行内删除。

use super::ListPage;
use crate::i18n;
use crate::resource::access::authorize;
use crate::resource::feedback::notify_error;
use crate::resource::{ResourceContract, ResourceOperation, ACTION_DELETE};
use kxed_livecell_sdui::{
    cell_text, ComponentEvent, ComponentOperation, EventContext, LiveError, LiveResult,
};
use serde_json::Value;

impl<R: ResourceContract> ListPage<R> {
    /// 删除一条记录，成功后重新取数。id 解析不出来时按未知事件报错，
    /// 因为那说明按钮参数与 `key_field` 已经对不上了。
    async fn delete(&mut self, params: &[Value], context: &mut EventContext<'_>) -> bool {
        let raw = params.first().map(|value| cell_text(Some(value)));
        let Some(id) = raw.and_then(|raw| raw.parse::<R::Id>().ok()) else {
            return false;
        };
        if !self.row_delete {
            context.notify(
                "warning",
                i18n::text(&self.locale, "fly-operation-denied", &[]),
            );
            return true;
        }
        let outcome = match authorize(
            self.resource.as_ref(),
            context.viewer(),
            Some(&id),
            ResourceOperation::Delete,
        )
        .await
        {
            Ok(_) => self.resource.delete(context.viewer(), &id).await,
            Err(error) => Err(error),
        };
        match outcome {
            Ok(()) => {
                self.table.load().await;
                let deleted = i18n::text(
                    &self.locale,
                    "fly-deleted",
                    &[("resource", R::label().into())],
                );
                context.notify("success", deleted);
            }
            Err(error) => notify_error(context, &self.locale, &error),
        }
        true
    }

    pub(super) async fn action(
        &mut self,
        event: &ComponentEvent,
        context: &mut EventContext<'_>,
    ) -> LiveResult {
        let selection = self.table.selection(context.field_store());
        if let Some(success) = self
            .actions
            .dispatch(
                self.resource.as_ref(),
                event,
                context,
                Some(selection.as_slice()),
            )
            .await
        {
            if success {
                self.table.load().await;
                self.table.clear_selection();
            }
            return Ok(());
        }
        match &event.operation {
            ComponentOperation::Call { params, .. }
                if event.target == ACTION_DELETE && self.delete(params, context).await =>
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
