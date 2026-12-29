//! `FlyTable` 的统一行/批量/工具条动作支持：复用 `ActionState` 实现 `OperationAction` 与 `procedure` 动作。

use super::FlyTable;
use crate::fly::ResourceError;
use crate::fly::resource::ResourceAction;
use crate::fly::resource::actions::{ActionOutcome, ActionState};
use crate::sdui::table::{Table, TableEvent};
use crate::sdui::{ComponentEvent, EventCtx, ProcedureRunner, Viewer, cell_text};

impl FlyTable {
    /// 为独立表格挂载统一动作（支持 `OperationAction` 与 `.run(procedure)` 的行动作、批量动作与工具条动作）。
    #[must_use]
    pub fn actions(mut self, actions: Vec<ResourceAction>) -> Self {
        let ns = self.name.clone();
        let state = ActionState::for_list(actions).with_namespace(ns);
        self.actions = Some(state);
        self
    }

    /// 指定记录主键字段名（缺省 `"id"`），用于绑定行动作与批量选中。
    #[must_use]
    pub fn key_field(mut self, field: &'static str) -> Self {
        self.key_field = field;
        self
    }

    /// 调整每行平铺动作上限（缺省 2）。
    #[must_use]
    pub fn row_inline_limit(mut self, limit: usize) -> Self {
        if let Some(actions) = self.actions.take() {
            self.actions = Some(actions.with_row_inline_limit(limit));
        }
        self
    }

    pub(super) async fn refresh_actions(
        &mut self,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
    ) -> Result<(), ResourceError> {
        let Some(actions) = self.actions.as_mut() else {
            return Ok(());
        };
        let key_field = self.key_field;
        let mut keys = Vec::new();
        let mut values = Vec::new();
        for record in self.table.records() {
            let id = cell_text(record.value().get(key_field));
            if !id.is_empty() {
                keys.push(id.clone());
                values.push((id, record.value().clone()));
            }
        }
        actions
            .refresh_standalone(viewer, runner, keys, true)
            .await?;
        actions.set_record_values(values);
        Ok(())
    }

    pub(super) async fn dispatch_action_event(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Option<TableEvent> {
        let actions = self.actions.as_mut()?;
        if actions.apply(event, ctx).await {
            return Some(TableEvent::Unchanged);
        }
        let selection = self.table.selection(ctx.field_store());
        let outcome = actions
            .dispatch_standalone(event, ctx, Some(&selection))
            .await?;
        let kept = match outcome {
            ActionOutcome::NoReload => return Some(TableEvent::Unchanged),
            ActionOutcome::Succeeded => Vec::new(),
            ActionOutcome::BulkCallFailed { failed } => failed,
        };
        let _ = self.reload(ctx).await;
        self.table.retain_selection(&kept, ctx);
        Some(TableEvent::Reload)
    }

    pub(super) fn apply_actions_to_table(&self, mut table: Table) -> Table {
        let Some(actions) = &self.actions else {
            return table;
        };
        table = actions.table(table, self.key_field, Vec::new, Vec::new(), None);
        if let Some(toolbar) = actions.toolbar(&self.table) {
            table = table.toolbar(toolbar);
        }
        table
    }
}
