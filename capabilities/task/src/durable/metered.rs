use crate::metrics::{StorageOperation, TaskMetrics};
use crate::storage::{
    ClaimedTasks, CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery,
    CronScan, CronStore, DeadCount, DeadLetterScan, DeadLetterStore, GraphAppendOutcome,
    GraphChildAdmission, GraphChildBatch, GraphChildrenQuery, GraphDefinition, GraphMapCheckpoint,
    GraphProgress, GraphStore, Inspection, NameCount, StatusCount, StoredCronOccurrence,
    StoredCronSchedule, StoredDeadLetter, StoredGraph, StoredGraphChild, StoredTask, TaskAdmission,
    TaskCheckpoint, TaskClaim, TaskLease, TaskLeaseSnapshot, TaskStore, TaskStoreError,
};
use crate::{CronScheduleId, TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::sync::Arc;
use std::time::Duration;

/// 按 operation 统计后台存储调用的成功次数与累计耗时，所有执行路径共用同一个入口，不在各调用点重复计时。
/// 接纳写入与启动健康检查不经过后台执行面，直接转发。
pub(super) struct MeteredStore {
    inner: Arc<dyn TaskStore>,
    metrics: Arc<TaskMetrics>,
}

impl MeteredStore {
    pub(super) fn new(inner: Arc<dyn TaskStore>, metrics: Arc<TaskMetrics>) -> Self {
        Self { inner, metrics }
    }

    fn time<'a, T: Send + 'a>(
        &'a self,
        operation: StorageOperation,
        call: TaskFuture<'a, Result<T, TaskStoreError>>,
    ) -> TaskFuture<'a, Result<T, TaskStoreError>> {
        Box::pin(async move {
            let timer = self.metrics.time_storage(operation);
            let result = call.await;
            if result.is_ok() {
                timer.succeeded();
            }
            result
        })
    }
}

macro_rules! metered {
    ($operation:ident, $method:ident($($arg:ident: $ty:ty),*) -> $output:ty) => {
        fn $method(&self, $($arg: $ty),*) -> TaskFuture<'_, Result<$output, TaskStoreError>> {
            self.time(StorageOperation::$operation, self.inner.$method($($arg),*))
        }
    };
}

impl TaskStore for MeteredStore {
    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        self.inner.admit(task)
    }
    fn admit_by(
        &self,
        task: TaskAdmission,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        self.inner.admit_by(task, deadline)
    }
    fn admit_all(
        &self,
        tasks: Vec<TaskAdmission>,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Vec<TaskId>, TaskStoreError>> {
        self.inner.admit_all(tasks, deadline)
    }
    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        self.inner.health()
    }
    #[cfg(feature = "storage-sql")]
    fn sql_store(&self) -> Option<crate::storage::SqlTaskStore> {
        self.inner.sql_store()
    }
    fn name_census(&self) -> TaskFuture<'_, Result<Vec<NameCount>, TaskStoreError>> {
        self.inner.name_census()
    }
    fn status_census(&self) -> TaskFuture<'_, Result<Vec<StatusCount>, TaskStoreError>> {
        self.inner.status_census()
    }
    fn dead_census(&self) -> TaskFuture<'_, Result<Vec<DeadCount>, TaskStoreError>> {
        self.inner.dead_census()
    }
    fn foreign_format_records(
        &self,
        readable: &'static [u8],
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::ForeignFormatRecord>, TaskStoreError>> {
        self.inner.foreign_format_records(readable, limit)
    }
    fn unfinished_named(
        &self,
        name: String,
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        self.inner.unfinished_named(name, limit)
    }
    fn control_rows(
        &self,
    ) -> TaskFuture<'_, Result<Vec<crate::storage::ControlRow>, TaskStoreError>> {
        self.inner.control_rows()
    }
    fn put_control(
        &self,
        row: crate::storage::ControlRow,
        expires_in: Option<Duration>,
    ) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        self.inner.put_control(row, expires_in)
    }
    fn delete_control(
        &self,
        kind: crate::storage::ControlKind,
        name: String,
    ) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        self.inner.delete_control(kind, name)
    }
    metered!(Inspect, get(id: TaskId) -> Option<StoredTask>);
    metered!(Inspect, inspect(id: TaskId) -> Inspection);
    metered!(Inspect, settled_among(ids: Vec<TaskId>) -> Vec<TaskId>);
    metered!(Inspect, observe_lease(lease: TaskLease) -> Option<TaskLeaseSnapshot>);
    metered!(Claim, claim(request: TaskClaim) -> Vec<StoredTask>);
    metered!(Claim, claim_rounds(request: TaskClaim) -> ClaimedTasks);
    metered!(Renew, renew(lease: TaskLease, duration: Duration) -> bool);
    metered!(Checkpoint, checkpoint(lease: TaskLease, checkpoint: TaskCheckpoint) -> bool);
    metered!(Finish, finish(lease: TaskLease, status: TaskStatus, result: Bytes, retention: Duration) -> bool);
    metered!(Finish, finish_with(lease: TaskLease, status: TaskStatus, result: Bytes, retention: Duration, followers: Vec<TaskAdmission>) -> bool);
    metered!(Cancel, cancel(id: TaskId, result: Bytes, retention: Duration, actor: Actor) -> Option<TaskStatus>);
    metered!(Cancel, cancel_by(id: TaskId, result: Bytes, retention: Duration, actor: Actor, deadline: tokio::time::Instant) -> Option<TaskStatus>);
    metered!(Cancel, cancel_pending(targets: Vec<(crate::storage::StoredTaskType, Bytes)>, limit: usize, retention: Duration, actor: Actor) -> (Vec<TaskId>, bool));
    metered!(Release, release(lease: TaskLease) -> bool);
    metered!(Prune, prune(limit: usize, grace: Duration) -> u64);
    metered!(Checkpoint, hold_unexplained(lease: TaskLease) -> Option<u32>);
    metered!(Health, clock() -> i64);
}

impl CronStore for MeteredStore {
    metered!(Cron, clock_unix_ms() -> i64);
    metered!(Cron, register_cron(schedule: CronAdmission) -> StoredCronSchedule);
    metered!(Cron, get_cron(id: CronScheduleId) -> Option<StoredCronSchedule>);
    metered!(Cron, scan_cron(request: CronScan) -> CronDue);
    metered!(Cron, advance_cron(advance: CronAdvance) -> bool);
    metered!(Cron, cancel_cron(id: CronScheduleId, incarnation: [u8; 16], retention: Duration, actor: Actor) -> bool);
    metered!(Cron, replace_cron(schedule: CronAdmission, incarnation: [u8; 16], next_due_unix_ms: Option<i64>) -> Option<StoredCronSchedule>);
    metered!(Cron, cron_occurrences(query: CronOccurrenceQuery) -> Vec<StoredCronOccurrence>);
    metered!(Cron, list_cron(request: CronList) -> Vec<StoredCronSchedule>);
    metered!(Cron, cron_catalog(request: CronCatalog) -> Vec<StoredCronSchedule>);
    metered!(Cron, latest_cron_occurrence(id: CronScheduleId, incarnation: [u8; 16]) -> Option<StoredCronOccurrence>);
}

impl DeadLetterStore for MeteredStore {
    metered!(DeadLetter, list_dead(scan: DeadLetterScan) -> Vec<StoredDeadLetter>);
    metered!(DeadLetter, requeue_dead(id: TaskId, replacement: TaskAdmission) -> bool);
    metered!(DeadLetter, purge_dead(ids: Vec<TaskId>, actor: Actor) -> u64);
}

impl GraphStore for MeteredStore {
    metered!(Graph, open_graph(root: TaskLease, definition: GraphDefinition) -> Option<StoredGraph>);
    metered!(Graph, append_graph_child(child: GraphChildAdmission) -> GraphAppendOutcome);
    metered!(Graph, append_graph_children(batch: GraphChildBatch) -> GraphAppendOutcome);
    metered!(Graph, seal_graph(root: TaskLease, emitted: u32) -> bool);
    metered!(Graph, checkpoint_graph_map(checkpoint: GraphMapCheckpoint) -> bool);
    metered!(Graph, begin_graph_reduce(root: TaskLease) -> bool);
    metered!(Graph, graph_progress(root: TaskLease) -> Option<GraphProgress>);
    metered!(Graph, graph_children(query: GraphChildrenQuery) -> Option<Vec<StoredGraphChild>>);
    metered!(Graph, batch_progress(root: TaskId) -> Option<crate::storage::BatchProgress>);
}
