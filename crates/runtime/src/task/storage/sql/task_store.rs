use super::{
    Inspection, SqlTaskStore, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease,
    TaskStore, TaskStoreError,
};
use crate::task::storage::{ControlKind, ControlRow, StoredTaskType};
use crate::task::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::time::Duration;

impl TaskStore for SqlTaskStore {
    fn is_ephemeral(&self) -> bool {
        self.ephemeral
    }

    fn sql_store(&self) -> Option<SqlTaskStore> {
        Some(self.clone())
    }

    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(self.admit_record(task, None))
    }

    fn admit_by(
        &self,
        task: TaskAdmission,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(self.admit_record(task, Some(deadline)))
    }

    fn admit_all(
        &self,
        tasks: Vec<TaskAdmission>,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Vec<TaskId>, TaskStoreError>> {
        Box::pin(self.admit_records(tasks, deadline))
    }

    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>> {
        self.gated(move |store| async move { store.read(id).await })
    }

    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Inspection, TaskStoreError>> {
        self.gated(move |store| async move { store.inspection(id).await })
    }

    fn settled_among(
        &self,
        ids: Vec<TaskId>,
    ) -> TaskFuture<'_, Result<Vec<TaskId>, TaskStoreError>> {
        self.background(move |store| async move { store.settled_records(ids).await })
    }

    fn observe_lease(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<crate::task::storage::TaskLeaseSnapshot>, TaskStoreError>>
    {
        self.background(move |store| async move { store.observe_execution_lease(lease).await })
    }

    /// 这个入口不带 `skipped`，被跳过的记录无处结算：交还它们的租约，留给 `claim_rounds` 的调用方领出结算。
    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        let claim = self.claim_limited(request);
        Box::pin(async move {
            let claimed = claim.await?;
            for lease in claimed.skipped.iter().filter_map(|record| record.lease) {
                let _ = self.release_lease(lease).await;
            }
            Ok(claimed.tasks)
        })
    }

    fn claim_rounds(
        &self,
        request: TaskClaim,
    ) -> TaskFuture<'_, Result<crate::task::storage::ClaimedTasks, TaskStoreError>> {
        Box::pin(self.claim_limited(request))
    }

    fn renew(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let renewed = self.renew_lease(lease, duration).await?;
            self.renew_exclusive(lease, renewed, duration).await
        })
    }

    /// 结论未知（`Err`）时不交还互斥占用：调用方会重试提交，占用留到有结论或到期。
    fn finish(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let finished = self.finish_record(lease, status, result, retention).await;
            if finished.is_ok() {
                self.release_exclusive(lease).await;
            }
            finished
        })
    }

    fn finish_with(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
        followers: Vec<TaskAdmission>,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        if followers.is_empty() {
            return self.finish(lease, status, result, retention);
        }
        Box::pin(async move {
            let finished = self
                .finish_following(lease, status, result, retention, followers)
                .await;
            if finished.is_ok() {
                self.release_exclusive(lease).await;
            }
            finished
        })
    }

    fn checkpoint(
        &self,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.checkpoint_record(lease, checkpoint))
    }

    fn cancel(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        let states = super::record::UNFINISHED_STATES;
        Box::pin(self.cancel_record(id, result, retention, actor, None, states))
    }

    fn cancel_by(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        let states = super::record::UNFINISHED_STATES;
        Box::pin(self.cancel_record(id, result, retention, actor, Some(deadline), states))
    }

    fn cancel_pending(
        &self,
        targets: Vec<(StoredTaskType, Bytes)>,
        limit: usize,
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<(Vec<TaskId>, bool), TaskStoreError>> {
        Box::pin(self.cancel_pending_records(targets, limit, retention, actor))
    }

    fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let released = self.release_record(lease).await;
            if released.is_ok() {
                self.release_exclusive(lease).await;
            }
            released
        })
    }

    fn prune(&self, limit: usize, grace: Duration) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        Box::pin(async move {
            let removed = self.prune_storage(limit, grace).await?;
            self.prune_control((removed < limit as u64).then_some(limit))
                .await;
            Ok(removed)
        })
    }

    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        Box::pin(self.check_health())
    }

    fn hold_unexplained(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<u32>, TaskStoreError>> {
        Box::pin(self.hold_unexplained_record(lease))
    }

    fn clock(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        self.background(|store| async move { store.database_clock().await })
    }

    fn group_commit_metrics(
        &self,
    ) -> Option<std::sync::Arc<crate::task::storage::GroupCommitMetrics>> {
        self.driver
            .release_group()
            .map(|group| group.metrics.clone())
    }

    fn set_due_skew_ms(&self, skew_ms: i64) {
        self.table_state
            .due_skew_ms
            .store(skew_ms, std::sync::atomic::Ordering::Relaxed);
    }

    fn name_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::task::storage::NameCount>, TaskStoreError>> {
        self.background(|store| async move { store.census().await })
    }

    fn status_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::task::storage::StatusCount>, TaskStoreError>> {
        self.background(|store| async move { store.census_by_status().await })
    }

    fn dead_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::task::storage::DeadCount>, TaskStoreError>> {
        self.background(|store| async move { store.dead_counts().await })
    }

    fn foreign_format_records(
        &self,
        readable: &'static [u8],
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<crate::task::storage::ForeignFormatRecord>, TaskStoreError>>
    {
        self.background(move |store| async move { store.foreign_records(readable, limit).await })
    }

    fn unfinished_named(
        &self,
        name: String,
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        self.background(move |store| async move { store.unfinished_records(name, limit).await })
    }

    fn control_rows(&self) -> TaskFuture<'_, Result<Vec<ControlRow>, TaskStoreError>> {
        self.background(|store| async move { store.read_control().await })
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
