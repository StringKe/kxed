use super::super::audit::UpdatedBy;
use super::{GraphPhase, SqlTaskStore, TaskStoreError};
use crate::task::storage::MAX_STORE_CLAIM_BATCH;
use crate::task::{TaskId, TaskMode, TaskStatus};
use sea_orm::ConnectionTrait;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use std::time::Duration;

impl SqlTaskStore {
    /// `by` 与 root 的终态来源一致：结算复制各 child 的提交者，取消写调用者。
    pub(in crate::task::storage::sql) async fn close_graph_children<C: ConnectionTrait>(
        &self,
        transaction: &C,
        id: TaskId,
        incarnation: [u8; 16],
        status: TaskStatus,
        retention: Duration,
        by: UpdatedBy<'_>,
    ) -> Result<(), TaskStoreError> {
        let Some(graph) = self
            .read_graph_record(transaction, id, incarnation, true)
            .await?
        else {
            return Ok(());
        };
        if status == TaskStatus::Succeeded {
            let stats = self
                .graph_child_stats(transaction, id, incarnation, graph.emitted, true)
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
        // 先按 root 主键读出 child 键，再按任务主键关闭：关联 EXISTS 会扫描整个 namespace 的活动行，MySQL 在可重复读下还会逐行加锁。
        let mut query = Query::select()
            .columns(["task_id", "task_incarnation"])
            .from(self.graph_children_table())
            .cond_where(self.graph_by_root(id, incarnation))
            .to_owned();
        if transaction.get_database_backend() == sea_orm::DbBackend::MySql {
            query.lock_exclusive();
        }
        let children = transaction
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .into_iter()
            .map(|row| {
                let corrupt = |_| TaskStoreError::CorruptRecord;
                let task: String = row.try_get("", "task_id").map_err(corrupt)?;
                let incarnation: String = row.try_get("", "task_incarnation").map_err(corrupt)?;
                Ok((task, incarnation))
            })
            .collect::<Result<Vec<_>, TaskStoreError>>()?;
        for chunk in children.chunks(MAX_STORE_CLAIM_BATCH) {
            let close = self
                .terminal(
                    TaskStatus::Cancelled,
                    graph.definition.cancelled_child_result.clone(),
                    retention,
                    by,
                )?
                .cond_where(self.scope())
                .and_where(Expr::col("id").is_in(chunk.iter().map(|(task, _)| task.clone())))
                .and_where(
                    Expr::tuple([Expr::col("id"), Expr::col("incarnation")])
                        .in_tuples(chunk.iter().cloned()),
                )
                .and_where(Expr::col("state").is_in(0_i64..6))
                .and_where(Expr::col("format_version").eq(super::super::FORMAT))
                .to_owned();
            transaction
                .execute(&close)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
        }
        Ok(())
    }
}
