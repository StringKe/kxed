use super::{
    Inspection, SqlTaskStore, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease,
    TaskStore, TaskStoreError,
};
use crate::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::time::Duration;

impl TaskStore for SqlTaskStore {
    fn sql_store(&self) -> Option<SqlTaskStore> {
        Some(self.clone())
    }

    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(self.admit_record(task, None))
    }

    fn admit_within(
        &self,
        task: TaskAdmission,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(self.admit_record(task, Some(deadline)))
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
        self.gated(move |store| async move { store.settled_records(ids).await })
    }

    fn observe_lease(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<crate::storage::TaskLeaseSnapshot>, TaskStoreError>> {
        self.background(move |store| async move { store.observe_execution_lease(lease).await })
    }

    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        let claim = self.claim_records(request);
        Box::pin(async move { claim.await.map(|claimed| claimed.tasks) })
    }

    fn claim_rounds(
        &self,
        request: TaskClaim,
    ) -> TaskFuture<'_, Result<crate::storage::ClaimedTasks, TaskStoreError>> {
        Box::pin(self.claim_records(request))
    }

    fn renew(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.renew_lease(lease, duration))
    }

    fn finish(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.finish_record(lease, status, result, retention))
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
        Box::pin(self.cancel_record(id, result, retention, actor, None))
    }

    fn cancel_within(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        Box::pin(self.cancel_record(id, result, retention, actor, Some(deadline)))
    }

    fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.release_lease(lease))
    }

    fn prune(&self, limit: usize, grace: Duration) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        Box::pin(self.prune_storage(limit, grace))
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

    fn name_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::NameCount>, TaskStoreError>> {
        self.background(|store| async move { store.census().await })
    }

    fn status_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::StatusCount>, TaskStoreError>> {
        self.background(|store| async move { store.census_by_status().await })
    }

    fn dead_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::DeadCount>, TaskStoreError>> {
        self.background(|store| async move { store.dead_counts().await })
    }
}
