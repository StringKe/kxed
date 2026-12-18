use super::super::audit::UpdatedBy;
use super::{transaction, GraphMapCheckpoint, GraphPhase, SqlTaskStore, TaskLease, TaskStoreError};
use crate::task::TaskMode;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction};

impl SqlTaskStore {
    pub(super) async fn seal_graph_record(
        &self,
        root: TaskLease,
        emitted: u32,
    ) -> Result<bool, TaskStoreError> {
        let Some(transaction) = self.graph_transaction(root).await? else {
            return Ok(false);
        };
        let result = async {
            let graph = self
                .read_graph_record(&*transaction, root.id, root.incarnation, true)
                .await?
                .ok_or(TaskStoreError::CorruptRecord)?;
            if graph.emitted != emitted {
                return Err(TaskStoreError::IdempotencyConflict);
            }
            let query = Query::update()
                .table(self.graphs_table())
                .value("sealed", 1_i64)
                .values(self.audit.updated(UpdatedBy::Creator))
                .cond_where(self.graph_by_root(root.id, root.incarnation))
                .to_owned();
            transaction
                .execute(&query)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
            Ok(true)
        }
        .await;
        transaction::complete(transaction, root, result).await
    }

    pub(super) async fn checkpoint_graph_map_record(
        &self,
        checkpoint: GraphMapCheckpoint,
    ) -> Result<bool, TaskStoreError> {
        checkpoint.validate()?;
        let root = checkpoint.root;
        let Some(transaction) = self.graph_transaction(root).await? else {
            return Ok(false);
        };
        let result = async {
            let graph = self
                .read_graph_record(&*transaction, root.id, root.incarnation, true)
                .await?
                .ok_or(TaskStoreError::CorruptRecord)?;
            if !graph.sealed
                || checkpoint.mapper_state.is_some()
                    != (graph.definition.mode == TaskMode::MapReduce)
            {
                return Err(TaskStoreError::InvalidRecord);
            }
            if graph.emitted != checkpoint.emitted {
                return Err(TaskStoreError::IdempotencyConflict);
            }
            if graph.phase != GraphPhase::Mapping {
                return if graph.mapper_state == checkpoint.mapper_state {
                    Ok(true)
                } else {
                    Err(TaskStoreError::IdempotencyConflict)
                };
            }
            let query = Query::update()
                .table(self.graphs_table())
                .value("phase", 1_i64)
                .value(
                    "mapper_state",
                    checkpoint.mapper_state.map(|state| state.to_vec()),
                )
                .values(self.audit.updated(UpdatedBy::Creator))
                .cond_where(self.graph_by_root(root.id, root.incarnation))
                .to_owned();
            transaction
                .execute(&query)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
            self.graph_task_phase(&transaction, root, 4).await?;
            Ok(true)
        }
        .await;
        transaction::complete(transaction, root, result).await
    }

    pub(super) async fn begin_graph_reduce_record(
        &self,
        root: TaskLease,
    ) -> Result<bool, TaskStoreError> {
        let Some(transaction) = self.graph_transaction(root).await? else {
            return Ok(false);
        };
        let result = async {
            let graph = self
                .read_graph_record(&*transaction, root.id, root.incarnation, true)
                .await?
                .ok_or(TaskStoreError::CorruptRecord)?;
            if graph.definition.mode != TaskMode::MapReduce || graph.phase == GraphPhase::Mapping {
                return Err(TaskStoreError::InvalidRecord);
            }
            let stats = self
                .graph_child_stats(
                    &*transaction,
                    root.id,
                    root.incarnation,
                    graph.emitted,
                    true,
                )
                .await?;
            if stats.terminal != graph.emitted {
                return Err(TaskStoreError::InvalidRecord);
            }
            let query = Query::update()
                .table(self.graphs_table())
                .value("phase", 2_i64)
                .values(self.audit.updated(UpdatedBy::Creator))
                .cond_where(self.graph_by_root(root.id, root.incarnation))
                .to_owned();
            transaction
                .execute(&query)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
            self.graph_task_phase(&transaction, root, 5).await?;
            Ok(true)
        }
        .await;
        transaction::complete(transaction, root, result).await
    }

    pub(super) async fn graph_task_phase(
        &self,
        transaction: &DatabaseTransaction,
        root: TaskLease,
        phase: i64,
    ) -> Result<(), TaskStoreError> {
        // 租约已在事务入口验证并锁定；不在事务中途用新时刻再次拒绝同一状态转换。
        let query = Query::update()
            .table(self.records_table())
            .value("state", phase)
            .values(self.audit.updated(UpdatedBy::Creator))
            .cond_where(self.by_id(root.id))
            .and_where(Expr::col("incarnation").eq(const_hex::encode(root.incarnation)))
            .to_owned();
        transaction
            .execute(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        Ok(())
    }
}
