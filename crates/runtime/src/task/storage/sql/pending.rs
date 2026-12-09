use super::{condition, record, SqlTaskStore, TaskStoreError, FORMAT};
use crate::task::storage::{StoredTaskType, MAX_STORE_CLAIM_BATCH, MAX_STORE_DECLARATIONS};
use crate::task::{TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use sea_orm::sea_query::{Expr, ExprTrait, Order, Query};
use sea_orm::ConnectionTrait;
use std::time::Duration;

impl SqlTaskStore {
    /// 无锁预读 `limit + 1` 条非图子任务候选后逐条附带 `PENDING_STATES` 条件执行取消（预读后被领取的记录不受影响，待执行图 root 连带关闭其子任务）。
    pub(super) async fn cancel_pending_records(
        &self,
        targets: Vec<(StoredTaskType, Bytes)>,
        limit: usize,
        retention: Duration,
        actor: Actor,
    ) -> Result<(Vec<TaskId>, bool), TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&limit)
            || targets.is_empty()
            || targets.len() > MAX_STORE_DECLARATIONS
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        let types = targets.iter().map(|(target, _)| target.clone()).collect();
        let query = Query::select()
            .columns(["id", "kind", "name", "version"])
            .from(self.records_table())
            .cond_where(self.scope())
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(Expr::col("state").is_in(record::PENDING_STATES))
            .cond_where(condition::declared(types))
            .and_where(Expr::exists(self.graph_child_link()).not())
            .order_by("id", Order::Asc)
            .to_owned();
        let rows = self
            .database
            .query_all_raw(self.limited(&query, limit as u64 + 1))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let more = rows.len() > limit;
        let mut cancelled = Vec::new();
        for row in rows.iter().take(limit) {
            let id = record::task_id(row)?;
            let kind = row.try_get::<i64>("", "kind").map_err(corrupt)?;
            let version = row.try_get::<i64>("", "version").map_err(corrupt)?;
            let declared = StoredTaskType {
                kind: condition::key_from_column(kind),
                name: row.try_get("", "name").map_err(corrupt)?,
                version: u32::try_from(version).map_err(corrupt)?,
            };
            let (_, result) = targets
                .iter()
                .find(|(target, _)| *target == declared)
                .ok_or(TaskStoreError::CorruptRecord)?;
            let states = record::PENDING_STATES;
            let status = self
                .cancel_record(id, result.clone(), retention, actor.clone(), None, states)
                .await?;
            if status == Some(TaskStatus::Cancelled) {
                cancelled.push(id);
            }
        }
        Ok((cancelled, more))
    }
}

fn corrupt<E>(_: E) -> TaskStoreError {
    TaskStoreError::CorruptRecord
}
