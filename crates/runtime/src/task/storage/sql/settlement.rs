use super::audit::UpdatedBy;
use super::schema::RETAINED;
use super::transaction::SqlTransaction;
use super::{record, SqlTaskStore, TaskId, TaskLease, TaskStatus, TaskStoreError, FORMAT};
use crate::task::storage::{retention_ms, MAX_STORED_TASK_BYTES, MAX_STORE_CLAIM_BATCH};
use bytes::Bytes;
use kxed_core::audit::{Actor, Stamp};
use sea_orm::sea_query::{Expr, ExprTrait, Order, Query, UpdateStatement};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use std::time::Duration;
use tokio::time::Instant;

pub(in crate::task::storage::sql) struct Finish {
    pub statement: UpdateStatement,
    pub lease: TaskLease,
    pub status: TaskStatus,
    pub retention: Duration,
    /// 结果字节数，group commit 按它计入排队上限。
    pub bytes: usize,
}

impl SqlTaskStore {
    pub(super) fn terminal(
        &self,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
        by: UpdatedBy<'_>,
    ) -> Result<UpdateStatement, TaskStoreError> {
        let retention = retention_ms(retention)?;
        if !status.is_terminal() || result.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        let mut statement = Query::update()
            .table(self.records_table())
            .value("state", record::code(status))
            .value("result", result.to_vec())
            .value("owner", Option::<String>::None)
            .value("lease_until", 0_i64)
            .value("expires", self.now().add(retention))
            .values(self.audit.updated(by))
            .to_owned();
        if status == TaskStatus::Dead {
            statement.value("dead_unix_ms", self.now());
        }
        Ok(statement)
    }

    pub(super) async fn finish_record(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> Result<bool, TaskStoreError> {
        let bytes = result.len();
        let statement = self
            .terminal(status, result, retention, UpdatedBy::Creator)?
            .cond_where(self.live_lease(lease)?)
            .to_owned();
        let finish = Finish {
            statement,
            lease,
            status,
            retention,
            bytes,
        };
        if let Some(group) = self.driver.group() {
            return self.grouped_finish(group, finish).await;
        }
        let store = self.clone();
        self.detach(|cutoff| async move { store.finish_until(finish, cutoff).await })
            .await
    }

    /// group commit 批次回滚后在当前后台任务内直接重做单条结算。
    pub(super) async fn finish_alone(&self, finish: Finish) -> Result<bool, TaskStoreError> {
        self.finish_until(finish, Default::default()).await
    }

    async fn finish_until(
        &self,
        finish: Finish,
        cutoff: super::transaction::Cutoff,
    ) -> Result<bool, TaskStoreError> {
        let Finish {
            statement,
            lease,
            status,
            retention,
            ..
        } = finish;
        let transaction = self.begin_locked_read_until(cutoff).await?;
        let updated = self
            .finish_on(&transaction, &statement, lease, status, retention)
            .await?;
        transaction.commit().await.map_err(|error| {
            crate::task::storage::backend::commit_unknown(error);
            TaskStoreError::CommitUnknown(lease.id)
        })?;
        Ok(updated)
    }

    pub(super) async fn finish_on(
        &self,
        transaction: &DatabaseTransaction,
        statement: &UpdateStatement,
        lease: TaskLease,
        status: TaskStatus,
        retention: Duration,
    ) -> Result<bool, TaskStoreError> {
        let updated = self.finish_update(transaction, statement).await?;
        if updated {
            self.close_graph_children(
                transaction,
                lease.id,
                lease.incarnation,
                status,
                retention,
                UpdatedBy::Creator,
            )
            .await?;
        }
        Ok(updated)
    }

    pub(super) async fn finish_update<C: ConnectionTrait>(
        &self,
        connection: &C,
        statement: &UpdateStatement,
    ) -> Result<bool, TaskStoreError> {
        Ok(connection
            .execute(statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected()
            == 1)
    }

    /// 按调用者身份写入取消终态并连带关闭图子任务（仅匹配 `states` 范围内的记录）；获取闸门、连接或 `BEGIN` 前超时确定未写入，语句发出后超时返回 `CommitUnknown`。
    pub(super) async fn cancel_record(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
        deadline: Option<Instant>,
        states: std::ops::Range<i64>,
    ) -> Result<Option<TaskStatus>, TaskStoreError> {
        let by = self.audit.stamp(&actor)?;
        let permit = match (&self.control_gate, deadline) {
            (None, _) => None,
            (Some(gate), None) => gate.foreground().await,
            (Some(gate), Some(deadline)) => tokio::time::timeout_at(deadline, gate.foreground())
                .await
                .map_err(|_| TaskStoreError::Overloaded)?,
        };
        let begin = self.begin_gated(permit, deadline);
        let transaction = match deadline {
            None => begin.await?,
            Some(deadline) => super::transaction::begun_before(deadline, begin).await?,
        };
        let store = self.clone();
        let cutoff = transaction.cutoff.clone();
        let cancel = self.detach_until(
            async move {
                store
                    .cancel_within(transaction, id, result, retention, &by, states)
                    .await
            },
            cutoff,
        );
        let Some(deadline) = deadline else {
            return cancel.await;
        };
        tokio::time::timeout_at(deadline, cancel)
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(id)))
    }

    async fn cancel_within(
        &self,
        transaction: SqlTransaction,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        by: &Stamp,
        states: std::ops::Range<i64>,
    ) -> Result<Option<TaskStatus>, TaskStoreError> {
        let statement = self
            .terminal(
                TaskStatus::Cancelled,
                result,
                retention,
                UpdatedBy::Actor(by),
            )?
            .cond_where(self.by_id(id))
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(Expr::col("state").is_in(states))
            .to_owned();
        let updated = transaction
            .execute(&statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected()
            == 1;
        if updated {
            let query = Query::select()
                .column("incarnation")
                .from(self.records_table())
                .cond_where(self.by_id(id))
                .to_owned();
            let row = transaction
                .query_one(&query)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?
                .ok_or(TaskStoreError::CorruptRecord)?;
            self.close_graph_children(
                &*transaction,
                id,
                record::incarnation(&row)?,
                TaskStatus::Cancelled,
                retention,
                UpdatedBy::Actor(by),
            )
            .await?;
        }
        let permit = transaction.commit_keeping_permit().await.map_err(|error| {
            crate::task::storage::backend::commit_unknown(error);
            TaskStoreError::CommitUnknown(id)
        })?;
        if updated {
            return Ok(Some(TaskStatus::Cancelled));
        }
        // 尾读已处于独立续跑任务内，共享同一截止时刻完成。
        let _permit = permit;
        Ok(self.read(id).await?.map(|record| record.status))
    }

    pub(super) async fn prune_records(
        &self,
        limit: usize,
        grace: Duration,
    ) -> Result<u64, TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&limit) {
            return Err(TaskStoreError::InvalidRecord);
        }
        let grace = i64::try_from(grace.as_millis()).map_err(|_| TaskStoreError::InvalidRecord)?;
        let expired = self
            .scope()
            .add(Expr::col("format_version").eq(FORMAT))
            .add(Expr::col("state").is_in(record::TERMINAL_STATES))
            .add(Expr::col("expires").lte(self.now().sub(grace)))
            .add(Expr::cust(RETAINED))
            .add(Expr::exists(self.graph_child_link()).not());
        let query = Query::select()
            .column("id")
            .from(self.records_table())
            .cond_where(expired.clone())
            .order_by("expires", Order::Asc)
            .order_by("id", Order::Asc)
            .to_owned();
        let ids = self
            .database
            .query_all_raw(self.limited(&query, limit as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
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
            .from_table(self.records_table())
            .cond_where(expired)
            .and_where(Expr::col("id").is_in(ids))
            .to_owned();
        Ok(self
            .execute_write(&statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected())
    }
}
