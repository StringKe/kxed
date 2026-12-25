use super::{RedisTaskStore, commit, record, retention, scripts};
use crate::task::storage::{
    ClaimedTasks, ControlKind, ControlRow, Inspection, MAX_STORE_CLAIM_BATCH, StoredTask,
    StoredTaskType, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease, TaskLeaseSnapshot,
    TaskStore, TaskStoreError,
};
use crate::task::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use serde_json::json;
use std::time::Duration;

mod lease;

impl TaskStore for RedisTaskStore {
    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(self.admit_record(task))
    }

    fn admit_all(
        &self,
        tasks: Vec<TaskAdmission>,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Vec<TaskId>, TaskStoreError>> {
        Box::pin(self.admit_records(tasks, deadline))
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
        Box::pin(self.observe_task_lease(token))
    }

    /// 该入口不返回 `skipped`，被跳过的记录无处结算：先行释放其租约，留待 `claim_rounds` 调用方领取结算。
    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        Box::pin(self.claim_tasks(request))
    }

    fn claim_rounds(
        &self,
        request: TaskClaim,
    ) -> TaskFuture<'_, Result<ClaimedTasks, TaskStoreError>> {
        Box::pin(self.claim_task_rounds(request))
    }

    fn renew(
        &self,
        token: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.renew_task(token, duration))
    }

    fn checkpoint(
        &self,
        token: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.checkpoint_task(token, checkpoint))
    }

    fn finish(
        &self,
        token: TaskLease,
        status: TaskStatus,
        result: Bytes,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.finish_task(token, status, result, duration))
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
        Box::pin(self.release_task(token))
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
            // 先按 `KEYS[1] = base` 触发脚本探活，Cluster 槽位迁移时会先刷新路由缓存，再核对目标主节点的 INFO 配置。
            self.eval(&scripts::CLOCK, "clock", json!({}), &[])
                .await
                .map(drop)?;
            self.backend_health().await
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

    fn set_due_skew_ms(&self, skew_ms: i64) {
        self.inner
            .due_skew_ms
            .store(skew_ms, std::sync::atomic::Ordering::Relaxed);
    }

    fn name_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::task::storage::NameCount>, TaskStoreError>> {
        Box::pin(self.census())
    }

    fn status_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::task::storage::StatusCount>, TaskStoreError>> {
        Box::pin(self.census_by_status())
    }

    fn dead_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::task::storage::DeadCount>, TaskStoreError>> {
        Box::pin(self.census_dead())
    }

    fn foreign_format_records(
        &self,
        readable: &'static [u8],
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<crate::task::storage::ForeignFormatRecord>, TaskStoreError>>
    {
        Box::pin(self.foreign_records(readable, limit))
    }

    fn unfinished_named(
        &self,
        name: String,
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<crate::task::storage::StoredTask>, TaskStoreError>> {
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
