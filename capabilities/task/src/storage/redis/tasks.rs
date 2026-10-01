use super::{commit, lease, record, retention, scripts, RedisTaskStore};
use crate::storage::{
    lease_millis, ClaimedTasks, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease,
    TaskLeaseSnapshot, TaskSnapshot, TaskStore, TaskStoreError, MAX_STORED_TASK_BYTES,
    MAX_STORE_CLAIM_BATCH,
};
use crate::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use fred::types::Value;
use kxed_core::audit::Actor;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// 领取脚本的一页回复：`(TaskId, 记录)` 列表、下一页位置与脚本内已隔离的 TaskId。
type ClaimPage = (Vec<Value>, usize, usize, Vec<String>);

/// 一次领取最多执行的脚本轮数；每轮至多检查 128 条，剩余积压留给下一次领取。
const MAX_CLAIM_ROUNDS: usize = 8;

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
        Box::pin(async move {
            let value = self.read(&scripts::TASKS, "get", id.to_string()).await?;
            if value.is_null() {
                Ok(None)
            } else {
                record::decode(value).map(Some)
            }
        })
    }

    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Option<TaskSnapshot>, TaskStoreError>> {
        Box::pin(async move {
            let value = self
                .read(&scripts::TASKS, "inspect", id.to_string())
                .await?;
            if value.is_null() {
                Ok(None)
            } else {
                record::snapshot(value).map(Some)
            }
        })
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
                    due_unix_millis: task.admission.due_unix_millis,
                    status: task.status,
                    attempt: 0,
                    sequence: 0,
                },
            }))
        })
    }

    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        let claim = self.claim_rounds(request);
        Box::pin(async move { claim.await.map(|claimed| claimed.tasks) })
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
            let mut index = 1usize;
            let mut offset = 0usize;
            let mut tasks = Vec::with_capacity(request.limit);
            let mut interrupted = None;
            let mut rounds = 0;
            while index <= declarations.len()
                && tasks.len() < request.limit
                && rounds < MAX_CLAIM_ROUNDS
            {
                rounds += 1;
                let claimed = self.eval(&scripts::CLAIM, "claim", json!({
                    "declarations": declarations, "index": index, "offset": offset,
                    "limit": request.limit - tasks.len(), "owner": const_hex::encode(request.owner),
                    "duration": lease_millis(request.lease_for)?, "by": by,
                }), &[]).await;
                let value = match claimed {
                    Ok(value) => value,
                    // 每次 eval 各自生效，前面已写入的租约必须交给调用方执行，不能丢到租期结束。
                    Err(error) if !tasks.is_empty() => {
                        interrupted = Some(error);
                        break;
                    }
                    Err(error) => return Err(error),
                };
                let (records, next_index, next_offset, isolated): ClaimPage =
                    value.convert().map_err(record::corrupt)?;
                for task_id in &isolated {
                    let task_id = task_id.as_str();
                    tracing::error!(task_id, "corrupt Task record moved to the quarantine set");
                }
                for entry in records {
                    let (id, value): (String, Value) = entry.convert().map_err(record::corrupt)?;
                    match record::decode(value) {
                        Ok(task) => tasks.push(task),
                        Err(_) => self.quarantine(id).await,
                    }
                }
                index = next_index;
                offset = next_offset;
            }
            Ok(ClaimedTasks { tasks, interrupted })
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
                json!({"lease": lease(token), "duration": lease_millis(duration)?}),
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
            self.task_flag("checkpoint", token, json!({"lease": lease(token), "due": checkpoint.due_unix_millis.to_string(), "state": record::code(checkpoint.status), "attempt": checkpoint.attempt, "sequence": checkpoint.sequence}), &[checkpoint.input]).await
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
            self.task_flag("finish", token, json!({"lease": lease(token), "state": record::code(status), "retention": retention(duration)?}), &[result]).await
        })
    }

    fn cancel(
        &self,
        id: TaskId,
        result: Bytes,
        duration: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        Box::pin(async move {
            if result.len() > MAX_STORED_TASK_BYTES {
                return Err(TaskStoreError::InvalidRecord);
            }
            let request = json!({"id": id.to_string(), "retention": retention(duration)?, "by": self.by(&actor)?});
            let value = self
                .eval(&scripts::TASKS, "cancel", request, &[result])
                .await
                .map_err(|error| commit(error, id))?;
            if value.is_null() {
                Ok(None)
            } else {
                record::status(value.convert().map_err(record::corrupt)?).map(Some)
            }
        })
    }

    fn release(&self, token: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let request = json!({"lease": lease(token), "by": self.by(&Actor::scheduler())?});
            self.task_flag("release", token, request, &[]).await
        })
    }

    fn prune(&self, limit: usize) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        Box::pin(async move {
            if !(1..=MAX_STORE_CLAIM_BATCH).contains(&limit) {
                return Err(TaskStoreError::InvalidRecord);
            }
            let (removed, isolated): (u64, Vec<String>) = self
                .eval(&scripts::PRUNE, "prune", json!({"limit": limit}), &[])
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
}

impl RedisTaskStore {
    /// 租约已由本次领取写入，记录却无法按本版本解释：移出 ready 索引，避免每个租期被重新领取并让整次领取失败。
    /// 隔离失败时记录保持租约，到期后下一次领取会再次尝试隔离。
    async fn quarantine(&self, task_id: String) {
        let task_id = task_id.as_str();
        let request = json!({"id": task_id});
        match self.eval(&scripts::CLAIM, "quarantine", request, &[]).await {
            Ok(_) => tracing::error!(task_id, "corrupt Task record moved to the quarantine set"),
            Err(error) => {
                tracing::error!(task_id, %error, "corrupt Task record could not be quarantined");
            }
        }
    }

    async fn task_flag(
        &self,
        operation: &str,
        token: TaskLease,
        request: serde_json::Value,
        bytes: &[Bytes],
    ) -> Result<bool, TaskStoreError> {
        let value = self
            .eval(&scripts::TASKS, operation, request, bytes)
            .await
            .map_err(|error| commit(error, token.id))?;
        if value.is_null() {
            Ok(false)
        } else {
            value.convert().map_err(record::corrupt)
        }
    }
}
