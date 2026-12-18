//! 列表页的导出与导入入口：点击后重新裁决，再整页跳到 host 的 `{list}/export` 或 `{list}/import`。
//! 导出带着当前的筛选、排序、搜索与可选 `?format=`；页码分页的总数超过上限时就地提示缩小筛选，不发起下载。

use super::ListPage;
use crate::fly::i18n;
use crate::fly::resource::feedback::notify_error;
use crate::fly::resource::transfer::MAX_EXPORT_ROWS;
use crate::fly::resource::{
    ActionKind, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
};
use crate::sdui::{ComponentEvent, EventCtx, LiveResult};

impl<R: ResourceContract> ListPage<R> {
    /// 事件指向已声明的导出或导入动作时给出其事件目标。
    pub(super) fn has_transfer_action(&self, event: &ComponentEvent) -> bool {
        self.actions.declared_transfer(&event.target).is_some()
    }

    pub(super) async fn transfer(&mut self, target: &str, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.transfer_target(target, ctx).await {
            Ok(url) => ctx.redirect(url),
            Err(error) => {
                notify_error(ctx, &error);
                let operation = self
                    .actions
                    .declared_transfer(target)
                    .map_or("transfer", |action| action.authorize_name());
                crate::fly::resource::denied::report::<R>(&error, operation, []).await;
            }
        }
        Ok(())
    }

    async fn transfer_target(
        &self,
        target: &str,
        ctx: &EventCtx<'_>,
    ) -> Result<String, ResourceError> {
        let denied = || ResourceError::builtin(ResourceErrorKind::Denied, "fly-action-denied");
        let action = self.actions.declared_transfer(target).ok_or_else(denied)?;
        let kind = action.kind();
        let needed = match kind {
            ActionKind::Import => {
                if !self.resource.supports_create() {
                    return Err(denied());
                }
                ResourceOperation::Create
            }
            _ => ResourceOperation::List,
        };
        self.access.require(needed)?;
        if !self
            .resource
            .authorize_action(ctx.viewer(), action.authorize_name(), None)
            .await?
        {
            return Err(denied());
        }
        if kind == ActionKind::Import {
            return Ok(self.routes.import());
        }
        if self.table.has_missing_filter_ref() {
            return Err(ResourceError::builtin(
                ResourceErrorKind::Invalid,
                "fly-export-filter-expired",
            ));
        }
        if self
            .table
            .snapshot()
            .total()
            .is_some_and(|total| total > MAX_EXPORT_ROWS)
        {
            let text = i18n::text(&ctx, "fly-export-too-many", &[]);
            return Err(ResourceError::new(ResourceErrorKind::Invalid, text));
        }
        let list = self.table.url_for(self.table.query());
        let query = list.split_once('?').map(|(_, query)| query);
        let base = self.routes.export();
        Ok(match (query, action.export_format()) {
            (Some(query), Some(format)) => format!("{base}?{query}&format={format}"),
            (Some(query), None) => format!("{base}?{query}"),
            (None, Some(format)) => format!("{base}?format={format}"),
            (None, None) => base,
        })
    }
}
