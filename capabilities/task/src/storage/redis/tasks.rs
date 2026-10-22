use super::claim::ClaimRounds;
use super::{commit, lease, record, retention, scripts, RedisTaskStore};
use crate::storage::{
    lease_ms, ClaimedTasks, ControlKind, ControlRow, Inspection, StoredTask, StoredTaskType,
    TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease, TaskLeaseSnapshot, TaskStore,
    TaskStoreError, MAX_STORED_TASK_BYTES, MAX_STORE_CLAIM_BATCH,
};
use crate::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use fred::types::Value;
use kxed_core::audit::Actor;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl TaskStore for RedisTaskStore {
    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(async move {
            task.validate()?;
            let metadata = record::Record::new(&task, self.inner.actor_id)?;
            let value = self
                .eval(
                    &scripts::TASKS,
                    "admit",
                    json!({"record": metadata}),
                    &[task.input],
                )
                .await
                .map_err(|error| commit(error, task.id))?;
            let id: String = value.convert().map_err(record::corrupt)?;
            id.parse().map_err(record::corrupt)
        })
    }

    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>> {
        Box::pin(self.stored(id))
    }

    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Inspection, TaskStoreError>> {
        Box::pin(self.inspection(id))
    }

    fn observe_lease(
        &self,
        token: TaskLease,
    ) -> TaskFuture<'_, Result<Option<TaskLeaseSnapshot>, TaskStoreError>> {
        Box::pin(async move {
            let value = self
                .eval(
                    &scripts::TASKS,
                    "observe",
                    json!({"lease": lease(token)}),
                    &[],
                )
                .await?;
            if value.is_null() {
                return Ok(None);
            }
            let (value, millis): (Value, u64) = value.convert().map_err(record::corrupt)?;
            let task = record::decode(value)?;
            if millis == 0 || task.lease != Some(token) {
                return Err(TaskStoreError::CorruptRecord);
            }
            Ok(Some(TaskLeaseSnapshot {
                remaining: Duration::from_millis(millis),
                task_type: task.admission.task_type,
                checkpoint: TaskCheckpoint {
                    input: task.admission.input,
                    due_unix_ms: task.admission.due_unix_ms,
                    status: task.status,
                    attempt: 0,
                    sequence: 0,
                },
            }))
        })
    }

    /// 这个入口不带 `skipped`，被跳过的记录无处结算：交还它们的租约，留给 `claim_rounds` 的调用方领出结算。
    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        let claim = self.claim_rounds(request);
        Box::pin(async move {
            let claimed = claim.await?;
            for lease in claimed.skipped.iter().filter_map(|record| record.lease) {
                let _ = self.release(lease).await;
            }
            Ok(claimed.tasks)
        })
    }

    fn claim_rounds(
        &self,
        request: TaskClaim,
    ) -> TaskFuture<'_, Result<ClaimedTasks, TaskStoreError>> {
        Box::pin(async move {
            request.validate()?;
            let mut declarations: Vec<_> = request
                .declarations
                .iter()
                .map(record::declaration)
                .collect();
            declarations.sort_unstable();
            declarations.dedup();
            let turn = self.inner.turn.fetch_add(1, Ordering::Relaxed) % declarations.len();
            declarations.rotate_left(turn);
            let by = self.by(&Actor::scheduler())?;
            let duration = lease_ms(request.lease_for)?;
            let limits = super::claim::limits(&request.limits);
            let mut rounds = ClaimRounds::new(request.limit);
            while let Some((level, index, offset, limit)) = rounds.next() {
                let claimed = self
                    .eval(
                        &scripts::CLAIM,
                        "claim",
                        json!({
                            "declarations": declarations, "level": level, "index": index, "offset": offset,
                            "limit": limit, "owner": const_hex::encode(request.owner),
                            "duration": duration, "by": by, "limits": limits,
                        }),
                        &[],
                    )
                    .await;
                for id in rounds.absorb(claimed)? {
                    self.quarantine(id).await;
                }
            }
            Ok(rounds.finish())
        })
    }

    fn renew(
        &self,
        token: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            self.task_flag(
                "renew",
                token,
                json!({"lease": lease(token), "duration": lease_ms(duration)?}),
                &[],
            )
            .await
        })
    }

    fn checkpoint(
        &self,
        token: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            if checkpoint.status.is_terminal() || checkpoint.input.len() > MAX_STORED_TASK_BYTES {
                return Err(TaskStoreError::InvalidRecord);
            }
            self.task_flag("checkpoint", token, json!({"lease": lease(token), "due": checkpoint.due_unix_ms.to_string(), "state": record::code(checkpoint.status), "attempt": checkpoint.attempt, "sequence": checkpoint.sequence}), &[checkpoint.input]).await
        })
    }

    fn finish(
        &self,
        token: TaskLease,
        status: TaskStatus,
        result: Bytes,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            if !status.is_terminal() || result.len() > MAX_STORED_TASK_BYTES {
                return Err(TaskStoreError::InvalidRecord);
            }
            self.settle_flag("finish", token, json!({"lease": lease(token), "state": record::code(status), "retention": retention(duration)?}), &[result]).await
        })
    }

    fn finish_with(
        &self,
        token: TaskLease,
        status: TaskStatus,
        result: Bytes,
        duration: Duration,
        followers: Vec<TaskAdmission>,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.finish_following(token, status, result, duration, followers))
    }

    fn cancel(
        &self,
        id: TaskId,
        result: Bytes,
        duration: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        Box::pin(async move {
            let by = self.by(&actor)?;
            self.cancel_record(id, result, &retention(duration)?, &by, false)
                .await
        })
    }

    fn cancel_pending(
        &self,
        targets: Vec<(StoredTaskType, Bytes)>,
        limit: usize,
        duration: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<(Vec<TaskId>, bool), TaskStoreError>> {
        Box::pin(self.cancel_pending_records(targets, limit, duration, actor))
    }

    fn release(&self, token: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let request = json!({"lease": lease(token), "by": self.by(&Actor::scheduler())?});
            self.settle_flag("release", token, request, &[]).await
        })
    }

    fn prune(&self, limit: usize, grace: Duration) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        Box::pin(async move {
            if !(1..=MAX_STORE_CLAIM_BATCH).contains(&limit) {
                return Err(TaskStoreError::InvalidRecord);
            }
            let grace =
                i64::try_from(grace.as_millis()).map_err(|_| TaskStoreError::InvalidRecord)?;
            let request = json!({"limit": limit, "grace": grace.to_string()});
            let (removed, isolated): (u64, Vec<String>) = self
                .eval(&scripts::PRUNE, "prune", request, &[])
                .await?
                .convert()
                .map_err(record::corrupt)?;
            for entry in &isolated {
                let entry = entry.as_str();
                tracing::error!(entry, "corrupt retention entry moved to the quarantine set");
            }
            Ok(removed)
        })
    }

    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        Box::pin(async move {
            self.backend_health().await?;
            self.eval(&scripts::CLOCK, "clock", json!({}), &[])
                .await
                .map(drop)
        })
    }

    fn hold_unexplained(
        &self,
        token: TaskLease,
    ) -> TaskFuture<'_, Result<Option<u32>, TaskStoreError>> {
        Box::pin(self.hold_unexplained_record(token))
    }

    fn clock(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        Box::pin(async move {
            self.eval(&scripts::CLOCK, "clock", json!({}), &[])
                .await?
                .convert()
                .map_err(record::corrupt)
        })
    }

    fn name_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::NameCount>, TaskStoreError>> {
        Box::pin(self.census())
    }

    fn status_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::StatusCount>, TaskStoreError>> {
        Box::pin(self.census_by_status())
    }

    fn dead_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::DeadCount>, TaskStoreError>> {
        Box::pin(self.census_dead())
    }

    fn foreign_format_records(
        &self,
        readable: &'static [u8],
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::ForeignFormatRecord>, TaskStoreError>> {
        Box::pin(self.foreign_records(readable, limit))
    }

    fn unfinished_named(
        &self,
        name: String,
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::StoredTask>, TaskStoreError>> {
        Box::pin(self.unfinished_records(name, limit))
    }

    fn control_rows(&self) -> TaskFuture<'_, Result<Vec<ControlRow>, TaskStoreError>> {
        Box::pin(self.read_control())
    }

    fn put_control(
        &self,
        row: ControlRow,
        expires_in: Option<Duration>,
    ) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        Box::pin(self.write_control(row, expires_in))
    }

    fn delete_control(
        &self,
        kind: ControlKind,
        name: String,
    ) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        Box::pin(self.remove_control(kind, name))
    }
}

impl RedisTaskStore {
    pub(super) async fn leased_eval(
        &self,
        operation: &str,
        token: TaskLease,
        request: serde_json::Value,
        bytes: &[Bytes],
    ) -> Result<Option<Value>, TaskStoreError> {
        let value = self
            .eval(&scripts::TASKS, operation, request, bytes)
            .await
            .map_err(|error| commit(error, token.id))?;
        Ok((!value.is_null()).then_some(value))
    }

    async fn task_flag(
        &self,
        operation: &str,
        token: TaskLease,
        request: serde_json::Value,
        bytes: &[Bytes],
    ) -> Result<bool, TaskStoreError> {
        match self.leased_eval(operation, token, request, bytes).await? {
            Some(value) => value.convert().map_err(record::corrupt),
            None => Ok(false),
        }
    }
}
