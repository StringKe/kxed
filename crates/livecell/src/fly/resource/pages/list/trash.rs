//! 列表页的回收站：同一地址加 `trashed=1`，取数改走 `list_deleted`，行操作只有恢复。
//! 列表级与每一行都要放行 `Restore`；批量恢复在写入前逐条重新裁决，任一条不放行整批不执行。

use super::ListPage;
use crate::fly::i18n::{self, msg, msg_with};
use crate::fly::resource::access::{authorize, authorize_bounded};
use crate::fly::resource::actions::ROW_ACTIONS_WIDTH;
use crate::fly::resource::feedback::notify_error;
use crate::fly::resource::{ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation};
use crate::fly::resource::{audit, denied};
use crate::sdui::table::MAX_PER_PAGE;
use crate::sdui::{
    Action, ClosureCtx, Color, ComponentEvent, ComponentOperation, EventCtx, Link, LiveError,
    LiveResult, MessageArg, RenderSink, SchemaComponent, Table, cell_text,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

/// 回收站开关的查询键，不带表格前缀，翻页与筛选写回地址时原样保留。
const TRASHED: &str = "trashed";
const ACTION_RESTORE: &str = "$resource.restore";

struct RestoreFailure {
    index: usize,
    error: ResourceError,
}

pub(super) fn requested(query: Option<&str>) -> bool {
    query.is_some_and(|query| {
        query
            .split('&')
            .any(|pair| pair == format!("{TRASHED}=1").as_str())
    })
}

impl<R: ResourceContract> ListPage<R> {
    /// 回收站与列表互相切换的页头链接；进出回收站都从第一页、无筛选开始。
    pub(super) fn trash_toggle(&self) -> Option<Link> {
        let index = self.routes.index();
        if self.trash {
            let label = msg_with("fly-back-to", vec![("resource", self.plural())]);
            return Some(
                Link::make(label, index)
                    .variant_default()
                    .skeleton(self.routes.skeletons().list.clone()),
            );
        }
        self.access.allows(ResourceOperation::Restore).then(|| {
            Link::make(msg("fly-trash-open"), format!("{index}?{TRASHED}=1"))
                .variant_default()
                .skeleton(self.routes.skeletons().list.clone())
        })
    }

    pub(super) fn plural(&self) -> MessageArg {
        MessageArg::from(R::localized_plural_label(&self.language))
    }

    pub(super) fn trash_heading(&self) -> String {
        i18n::text(
            &self.language,
            "fly-trash-heading",
            &[("resource", self.plural())],
        )
    }

    /// 回收站里没有整行链接与删除：已删除的记录没有详情页，行操作只有放行了 `Restore` 的恢复。
    pub(super) fn trash_table(&self, table: Table) -> Table {
        let allowed: BTreeSet<String> = self
            .row_access
            .iter()
            .filter(|(_, access)| access.allows(ResourceOperation::Restore))
            .map(|(key, _)| key.clone())
            .collect();
        let allowed = Arc::new(allowed);
        let table = table
            .empty_heading(msg("fly-trash-empty"))
            .empty_description(msg("fly-trash-empty-description"));
        if allowed.is_empty() {
            return table;
        }
        table
            .row_action(RestoreRow {
                allowed: allowed.clone(),
                key_field: R::key_field(),
            })
            .fixed_actions(ROW_ACTIONS_WIDTH)
            .selectable()
            .bulk_action(RestoreSelection { allowed })
    }

    /// 回收站只认恢复事件：带一个 id 是行内恢复，不带参数是对当前选中的批量恢复。
    pub(super) async fn trash_event(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return Ok(());
        };
        if event.target != ACTION_RESTORE {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        let keys = match params.as_slice() {
            [] => self.table.selection(ctx.field_store()),
            [id] => vec![cell_text(Some(id))],
            _ => Vec::new(),
        };
        let ids = if params.is_empty() && keys.is_empty() {
            Err(ResourceError::builtin(
                ResourceErrorKind::Invalid,
                "fly-bulk-reselect",
            ))
        } else {
            self.restore_ids(&keys, ctx).await
        };
        let ids = match ids {
            Ok(ids) => ids,
            Err(error) => {
                self.reload(ctx).await;
                notify_error(ctx, &error);
                denied::report::<R>(&error, "restore", keys).await;
                return Ok(());
            }
        };
        let restored = self.restore_records(&ids, ctx).await;
        self.reload(ctx).await;
        match restored {
            Ok(()) => {
                self.note_mutation_reloaded();
                self.table.retain_selection(&[], ctx);
                if !self.take_operation_feedback(ctx.viewer()) {
                    let resource = R::localized_label(&ctx).into();
                    let count = MessageArg::from(i64::try_from(ids.len()).unwrap_or_default());
                    let done = i18n::text(
                        &ctx,
                        "fly-restored",
                        &[("resource", resource), ("count", count)],
                    );
                    ctx.notify("success", done);
                }
            }
            Err(RestoreFailure { index, error }) if params.is_empty() => {
                self.table.retain_selection(&[], ctx);
                self.clear_pending_feedback(ctx.viewer());
                let remaining = ids.len() - index - 1;
                let message = i18n::text(
                    &ctx,
                    "fly-bulk-restore-stopped",
                    &[
                        ("id", ids[index].to_string().into()),
                        (
                            "restored",
                            MessageArg::from(i64::try_from(index).unwrap_or_default()),
                        ),
                        (
                            "unattempted",
                            MessageArg::from(i64::try_from(remaining).unwrap_or_default()),
                        ),
                        ("error", error.localized_message(&ctx).into()),
                    ],
                );
                ctx.notify(error.level(), message);
            }
            Err(RestoreFailure { error, .. }) => {
                self.clear_pending_feedback(ctx.viewer());
                notify_error(ctx, &error);
                denied::report::<R>(&error, "restore", keys).await;
            }
        }
        Ok(())
    }

    async fn restore_ids(
        &self,
        keys: &[String],
        ctx: &EventCtx<'_>,
    ) -> Result<Vec<R::Id>, ResourceError> {
        let denied = || ResourceError::builtin(ResourceErrorKind::Denied, "fly-action-denied");
        let unique: BTreeSet<&String> = keys.iter().collect();
        if keys.is_empty() || keys.len() > MAX_PER_PAGE as usize || unique.len() != keys.len() {
            return Err(denied());
        }
        let loaded: BTreeSet<String> = self
            .table
            .loaded_records()
            .iter()
            .map(|row| cell_text(row.value().get(R::key_field())))
            .collect();
        let mut ids = Vec::with_capacity(keys.len());
        for key in keys {
            let id = key.parse::<R::Id>().map_err(|_| denied())?;
            if !loaded.contains(key) || id.to_string() != *key {
                return Err(denied());
            }
            ids.push(id);
        }
        let (resource, viewer) = (self.resource.as_ref(), ctx.viewer());
        authorize(resource, viewer, None, ResourceOperation::List)
            .await?
            .require(ResourceOperation::Restore)?;
        let checks = ids.iter().map(|id| async move {
            authorize(resource, viewer, Some(id), ResourceOperation::Restore).await
        });
        authorize_bounded(checks).await?;
        Ok(ids)
    }

    async fn restore_records(
        &self,
        ids: &[R::Id],
        ctx: &EventCtx<'_>,
    ) -> Result<(), RestoreFailure> {
        for (index, id) in ids.iter().enumerate() {
            self.resource
                .restore(ctx.viewer(), id)
                .await
                .map_err(|error| RestoreFailure { index, error })?;
            audit::record_mutation::<R>(ctx.viewer(), "restore", [id.to_string()], &Value::Null)
                .await;
        }
        Ok(())
    }
}

/// 一行的恢复按钮，与行内删除同一种 compact subtle 外观；恢复不毁数据，不要确认。
struct RestoreRow {
    allowed: Arc<BTreeSet<String>>,
    key_field: &'static str,
}

impl SchemaComponent for RestoreRow {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let id = cell_text(ctx.get(self.key_field));
        if id.is_empty() || !self.allowed.contains(&id) {
            return;
        }
        Action::make(ACTION_RESTORE)
            .label(msg("fly-restore"))
            .subtle()
            .color(Color::Warning)
            .key(format!("{ACTION_RESTORE}:{id}"))
            .arguments([Value::String(id)])
            .render_schema(ctx, sink);
    }
}

/// 选中的每一行都放行了恢复才出现批量按钮；执行时按表格当下的选中集合逐条重新裁决。
struct RestoreSelection {
    allowed: Arc<BTreeSet<String>>,
}

impl SchemaComponent for RestoreSelection {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(ids) = ctx.get("selected").and_then(Value::as_array) else {
            return;
        };
        let granted = ids
            .iter()
            .all(|id| id.as_str().is_some_and(|id| self.allowed.contains(id)));
        if ids.is_empty() || !granted {
            return;
        }
        Action::make(ACTION_RESTORE)
            .label(msg("fly-restore-selected"))
            .outline()
            .color(Color::Warning)
            .key(ACTION_RESTORE)
            .render_schema(ctx, sink);
    }
}
