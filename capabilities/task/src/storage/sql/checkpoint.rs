use super::audit::UpdatedBy;
use super::{record, SqlTaskStore, TaskCheckpoint, TaskLease, TaskStoreError, TABLE};
use crate::storage::MAX_STORED_TASK_BYTES;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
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
        let statement = Query::update()
            .table(TABLE)
            .value("input", checkpoint.input.to_vec())
            .value("due_unix_millis", checkpoint.due_unix_millis)
            .value("state", state)
            .values(self.audit.updated(UpdatedBy::Creator))
            .cond_where(condition.clone())
            .to_owned();
        if connection
            .execute(&statement)
            .await
            .map_err(|error| {
                crate::storage::backend::commit_unknown(error);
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
            .from(TABLE)
            .cond_where(condition)
            .and_where(Expr::col("input").eq(checkpoint.input.to_vec()))
            .and_where(Expr::col("due_unix_millis").eq(checkpoint.due_unix_millis))
            .and_where(Expr::col("state").eq(state))
            .to_owned();
        Ok(connection
            .query_one(&query)
            .await
            .map_err(|error| {
                crate::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(lease.id)
            })?
            .is_some())
    }
}
