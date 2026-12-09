use super::audit::UpdatedBy;
use super::{record, SqlTaskStore, TaskCheckpoint, TaskLease, TaskStoreError};
use crate::task::storage::MAX_STORED_TASK_BYTES;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    pub(super) async fn checkpoint_record(
        &self,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> Result<bool, TaskStoreError> {
        if checkpoint.status.is_terminal() || checkpoint.input.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        match self.driver.group() {
            Some(group) => self.grouped_checkpoint(group, lease, checkpoint).await,
            None => self.checkpoint_on(&self.database, lease, &checkpoint).await,
        }
    }

    pub(super) async fn checkpoint_on<C: ConnectionTrait>(
        &self,
        connection: &C,
        lease: TaskLease,
        checkpoint: &TaskCheckpoint,
    ) -> Result<bool, TaskStoreError> {
        let state = record::code(checkpoint.status);
        let condition = self.live_lease(lease)?;
        let generation =
            i64::try_from(lease.generation).map_err(|_| TaskStoreError::InvalidRecord)?;
        let attempt = i64::from(checkpoint.attempt);
        let sequence =
            i64::try_from(checkpoint.sequence).map_err(|_| TaskStoreError::InvalidRecord)?;
        // 与 Redis 后端同一规则：同一租约内 attempt 或写序号倒退的迟到写入不生效，换租约后重新计。
        let ordered = Cond::any()
            .add(Expr::col("cp_generation").ne(generation))
            .add(
                Cond::all()
                    .add(Expr::col("cp_attempt").lte(attempt))
                    .add(Expr::col("cp_sequence").lte(sequence)),
            );
        let statement = Query::update()
            .table(self.records_table())
            .value("input", checkpoint.input.to_vec())
            .value("due_unix_ms", checkpoint.due_unix_ms)
            .value("state", state)
            .value("cp_generation", generation)
            .value("cp_attempt", attempt)
            .value("cp_sequence", sequence)
            .values(self.audit.updated(UpdatedBy::Creator))
            .cond_where(condition.clone().add(ordered))
            .to_owned();
        if connection
            .execute(&statement)
            .await
            .map_err(|error| {
                crate::task::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(lease.id)
            })?
            .rows_affected()
            == 1
        {
            return Ok(true);
        }
        // MySQL 可把重复写入报告为零行，需要确认检查点仍属于有效租约。
        let query = Query::select()
            .column("id")
            .from(self.records_table())
            .cond_where(condition)
            .and_where(Expr::col("input").eq(checkpoint.input.to_vec()))
            .and_where(Expr::col("due_unix_ms").eq(checkpoint.due_unix_ms))
            .and_where(Expr::col("state").eq(state))
            .and_where(Expr::col("cp_generation").eq(generation))
            .and_where(Expr::col("cp_attempt").eq(attempt))
            .and_where(Expr::col("cp_sequence").eq(sequence))
            .to_owned();
        Ok(connection
            .query_one(&query)
            .await
            .map_err(|error| {
                crate::task::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(lease.id)
            })?
            .is_some())
    }
}
