use super::super::claim::ClaimRounds;
use super::{commit, record, retention, scripts, RedisTaskStore};
use crate::task::storage::{
    lease_ms, ClaimedTasks, StoredTask, TaskCheckpoint, TaskClaim, TaskLease, TaskLeaseSnapshot,
    TaskStore as _, TaskStoreError, MAX_STORED_TASK_BYTES,
};
use crate::task::TaskStatus;
use bytes::Bytes;
use fred::types::Value;
use kxed_core::audit::Actor;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl RedisTaskStore {
    pub(super) async fn observe_task_lease(
        &self,
        token: TaskLease,
    ) -> Result<Option<TaskLeaseSnapshot>, TaskStoreError> {
        let value = self
            .eval(
                &scripts::TASKS,
                "observe",
                json!({"lease": super::super::lease(token)}),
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
    }

    pub(super) async fn claim_tasks(
        &self,
        request: TaskClaim,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        let claimed = self.claim_rounds(request).await?;
        for lease in claimed.skipped.iter().filter_map(|record| record.lease) {
            let _ = self.release(lease).await;
        }
        Ok(claimed.tasks)
    }

    pub(super) async fn claim_task_rounds(
        &self,
        request: TaskClaim,
    ) -> Result<ClaimedTasks, TaskStoreError> {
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
        let limits = super::super::claim::limits(&request.limits);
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
                        "due_skew": self.due_skew(),
                    }),
                    &[],
                )
                .await;
            for id in rounds.absorb(claimed)? {
                self.quarantine(id).await;
            }
        }
        Ok(rounds.finish())
    }

    pub(super) async fn renew_task(
        &self,
        token: TaskLease,
        duration: Duration,
    ) -> Result<bool, TaskStoreError> {
        self.task_flag(
            "renew",
            token,
            json!({"lease": super::super::lease(token), "duration": lease_ms(duration)?}),
            &[],
        )
        .await
    }

    pub(super) async fn checkpoint_task(
        &self,
        token: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> Result<bool, TaskStoreError> {
        if checkpoint.status.is_terminal() || checkpoint.input.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        self.task_flag(
            "checkpoint",
            token,
            json!({
                "lease": super::super::lease(token),
                "due": checkpoint.due_unix_ms.to_string(),
                "state": record::code(checkpoint.status),
                "attempt": checkpoint.attempt,
                "sequence": checkpoint.sequence,
            }),
            &[checkpoint.input],
        )
        .await
    }

    pub(super) async fn finish_task(
        &self,
        token: TaskLease,
        status: TaskStatus,
        result: Bytes,
        duration: Duration,
    ) -> Result<bool, TaskStoreError> {
        if !status.is_terminal() || result.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        self.settle_flag(
            "finish",
            token,
            json!({
                "lease": super::super::lease(token),
                "state": record::code(status),
                "retention": retention(duration)?,
            }),
            &[result],
        )
        .await
    }

    pub(super) async fn release_task(&self, token: TaskLease) -> Result<bool, TaskStoreError> {
        let request =
            json!({"lease": super::super::lease(token), "by": self.by(&Actor::scheduler())?});
        self.settle_flag("release", token, request, &[]).await
    }

    pub(in crate::task::storage::redis) async fn leased_eval(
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
