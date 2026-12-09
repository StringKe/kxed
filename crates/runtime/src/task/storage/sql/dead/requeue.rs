use super::super::audit::UpdatedBy;
use super::super::{SqlTaskStore, TaskAdmission, TaskStoreError};
use crate::task::storage::MAX_DEAD_LETTER_PAGE;
use crate::task::TaskId;
use kxed_core::audit::Actor;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    /// 删除死信与接纳替代记录在同一事务：替代记录继承死信上的幂等键，删除先行才不撞唯一索引。
    pub(super) async fn requeue_dead_record(
        &self,
        id: TaskId,
        replacement: TaskAdmission,
    ) -> Result<bool, TaskStoreError> {
        replacement.validate()?;
        let by = self.audit.stamp(&replacement.actor)?;
        let insert = self.insert_task(&replacement, *uuid::Uuid::new_v4().as_bytes(), &by)?;
        let removed = Query::delete()
            .from_table(self.records_table())
            .cond_where(self.dead())
            .and_where(Expr::col("id").eq(id.to_string()))
            .to_owned();
        let transaction = self.begin_transaction().await?;
        let deleted = transaction
            .execute(&removed)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected();
        if deleted != 1 {
            let _ = transaction.rollback().await;
            return Ok(false);
        }
        let inserted = transaction
            .execute(&insert)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected();
        if inserted != 1 {
            let _ = transaction.rollback().await;
            return Err(TaskStoreError::IdempotencyConflict);
        }
        transaction.commit().await.map_err(|error| {
            crate::task::storage::backend::commit_unknown(error);
            TaskStoreError::CommitUnknown(replacement.id)
        })?;
        Ok(true)
    }

    pub(super) async fn purge_dead_records(
        &self,
        ids: Vec<TaskId>,
        actor: Actor,
    ) -> Result<u64, TaskStoreError> {
        if ids.len() > MAX_DEAD_LETTER_PAGE {
            return Err(TaskStoreError::InvalidRecord);
        }
        if ids.is_empty() {
            return Ok(0);
        }
        let by = self.audit.stamp(&actor)?;
        let statement = Query::update()
            .table(self.records_table())
            .value("expires", self.now())
            .values(self.audit.updated(UpdatedBy::Actor(&by)))
            .cond_where(self.dead())
            .and_where(Expr::col("id").is_in(ids.iter().map(ToString::to_string)))
            .to_owned();
        Ok(self
            .execute_write(&statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected())
    }
}
