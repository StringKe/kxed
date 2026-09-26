use super::super::audit::UpdatedBy;
use super::{GraphPhase, SqlTaskStore, TaskStoreError, CHILDREN};
use crate::{TaskId, TaskMode, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use std::time::Duration;

impl SqlTaskStore {
    /// `by` 与 root 的终态来源一致：结算复制各 child 的提交者，取消写调用者。
    pub(in crate::storage::sql) async fn close_graph_children(
        &self,
        transaction: &DatabaseTransaction,
        id: TaskId,
        incarnation: [u8; 16],
        status: TaskStatus,
        retention: Duration,
        by: UpdatedBy<'_>,
    ) -> Result<(), TaskStoreError> {
        let Some(graph) = self.read_graph_record(transaction, id, incarnation).await? else {
            return Ok(());
        };
        if status == TaskStatus::Succeeded {
            let stats = self
                .graph_child_stats(transaction, id, incarnation, graph.emitted)
                .await?;
            if graph.phase == GraphPhase::Mapping
                || stats.terminal != graph.emitted
                || (graph.definition.mode == TaskMode::MapReduce
                    && graph.phase != GraphPhase::Reducing)
            {
                return Err(TaskStoreError::InvalidRecord);
            }
            return Ok(());
        }
        let table = super::super::TABLE;
        let children = Query::select()
            .expr(Expr::val(1_i64))
            .from(CHILDREN)
            .cond_where(self.graph_by_root(id, incarnation))
            .and_where(Expr::col((CHILDREN, "namespace")).equals((table, "namespace")))
            .and_where(Expr::col((CHILDREN, "task_id")).equals((table, "id")))
            .and_where(Expr::col((CHILDREN, "task_incarnation")).equals((table, "incarnation")))
            .to_owned();
        let close = self
            .terminal(
                TaskStatus::Cancelled,
                graph.definition.cancelled_child_result,
                retention,
                by,
            )?
            .cond_where(self.scope())
            .and_where(Expr::col("state").is_in(0_i64..6))
            .and_where(Expr::col("format_version").eq(super::super::FORMAT))
            .and_where(Expr::exists(children))
            .to_owned();
        transaction
            .execute(&close)
            .await
            .map_err(crate::storage::backend::unavailable)?;
        Ok(())
    }
}
