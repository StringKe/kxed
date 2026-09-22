use super::{record, SqlTaskStore, TaskId, TaskLease, TaskStatus, TaskStoreError, FORMAT, TABLE};
use crate::storage::{MAX_STORED_TASK_BYTES, MAX_STORE_CLAIM_BATCH};
use bytes::Bytes;
use sea_orm::sea_query::{Expr, ExprTrait, Order, Query, UpdateStatement};
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::time::Duration;

impl SqlTaskStore {
    pub(super) fn terminal(
        &self,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> Result<UpdateStatement, TaskStoreError> {
        let retention =
            i64::try_from(retention.as_millis()).map_err(|_| TaskStoreError::InvalidRecord)?;
        if !status.is_terminal() || retention <= 0 || result.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(Query::update()
            .table(TABLE)
            .value("state", record::code(status))
            .value("result", result.to_vec())
            .value("owner", Option::<String>::None)
            .value("lease_until", 0_i64)
            .value("expires", self.now().add(retention))
            .to_owned())
    }

    pub(super) async fn finish_record(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> Result<bool, TaskStoreError> {
        let statement = self
            .terminal(status, result, retention)?
            .cond_where(self.live_lease(lease)?)
            .to_owned();
        let transaction = self
            .database
            .begin()
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        let updated = transaction
            .execute(&statement)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .rows_affected()
            == 1;
        if updated {
            self.close_graph_children(&transaction, lease.id, lease.incarnation, status, retention)
                .await?;
        }
        transaction
            .commit()
            .await
            .map_err(|_| TaskStoreError::CommitUnknown(lease.id))?;
        Ok(updated)
    }

    pub(super) async fn cancel_record(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
    ) -> Result<Option<TaskStatus>, TaskStoreError> {
        let statement = self
            .terminal(TaskStatus::Cancelled, result, retention)?
            .cond_where(self.by_id(id))
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(Expr::col("state").is_in(0_i64..6))
            .to_owned();
        let transaction = self
            .database
            .begin()
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        let updated = transaction
            .execute(&statement)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .rows_affected()
            == 1;
        if updated {
            let query = Query::select()
                .column("incarnation")
                .from(TABLE)
                .cond_where(self.by_id(id))
                .to_owned();
            let row = transaction
                .query_one(&query)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?
                .ok_or(TaskStoreError::CorruptRecord)?;
            self.close_graph_children(
                &transaction,
                id,
                record::incarnation(&row)?,
                TaskStatus::Cancelled,
                retention,
            )
            .await?;
        }
        transaction
            .commit()
            .await
            .map_err(|_| TaskStoreError::CommitUnknown(id))?;
        Ok(self.read(id).await?.map(|record| record.status))
    }

    pub(super) async fn prune_records(&self, limit: usize) -> Result<u64, TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&limit) {
            return Err(TaskStoreError::InvalidRecord);
        }
        let expired = self
            .scope()
            .add(Expr::col("format_version").eq(FORMAT))
            .add(Expr::col("state").is_in(6_i64..11))
            .add(Expr::col("expires").lte(self.now()))
            .add(Expr::exists(self.graph_child_link()).not());
        let query = Query::select()
            .column("id")
            .from(TABLE)
            .cond_where(expired.clone())
            .order_by("expires", Order::Asc)
            .order_by("id", Order::Asc)
            .limit(limit as u64)
            .to_owned();
        let ids = self
            .database
            .query_all(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .into_iter()
            .map(|row| {
                row.try_get::<String>("", "id")
                    .map_err(|_| TaskStoreError::CorruptRecord)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if ids.is_empty() {
            return Ok(0);
        }
        let statement = Query::delete()
            .from_table(TABLE)
            .cond_where(expired)
            .and_where(Expr::col("id").is_in(ids))
            .to_owned();
        Ok(self
            .database
            .execute(&statement)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .rows_affected())
    }
}
