use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    ClaimedTasks, CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery,
    CronScan, CronStore, DeadLetterScan, DeadLetterStore, GraphAppendOutcome, GraphChildAdmission,
    GraphChildBatch, GraphChildrenQuery, GraphDefinition, GraphMapCheckpoint, GraphProgress,
    GraphStore, Inspection, NameCount, StatusCount, StoredCronOccurrence, StoredCronSchedule,
    StoredDeadLetter, StoredGraph, StoredGraphChild, StoredTask, TaskAdmission, TaskCheckpoint,
    TaskClaim, TaskLease, TaskLeaseSnapshot, TaskStore, TaskStoreError,
};
use kxed_runtime::task::{CronScheduleId, TaskFuture, TaskId, TaskStatus};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 前若干次 `requeue_dead` 照常转发，计数用尽后返回 `Unavailable`，模拟一页处理到中途时存储掉线。
pub struct FailingRequeue(pub Arc<dyn TaskStore>, AtomicUsize);

impl FailingRequeue {
    pub fn after(store: Arc<dyn TaskStore>, successes: usize) -> Arc<Self> {
        Arc::new(Self(store, AtomicUsize::new(successes)))
    }

    /// 存储恢复：之后的 `requeue_dead` 全部转发。
    pub fn heal(&self) {
        self.1.store(usize::MAX, Ordering::Release);
    }
}

macro_rules! forward {
    ($method:ident($($arg:ident: $ty:ty),* $(,)?) -> $output:ty) => {
        fn $method(&self, $($arg: $ty),*) -> TaskFuture<'_, Result<$output, TaskStoreError>> {
            self.0.$method($($arg),*)
        }
    };
}

impl TaskStore for FailingRequeue {
    forward!(clock() -> i64);
    forward!(admit(task: TaskAdmission) -> TaskId);
    forward!(get(id: TaskId) -> Option<StoredTask>);
    forward!(inspect(id: TaskId) -> Inspection);
    forward!(settled_among(ids: Vec<TaskId>) -> Vec<TaskId>);
    forward!(observe_lease(lease: TaskLease) -> Option<TaskLeaseSnapshot>);
    forward!(claim(request: TaskClaim) -> Vec<StoredTask>);
    forward!(claim_rounds(request: TaskClaim) -> ClaimedTasks);
    forward!(renew(lease: TaskLease, duration: Duration) -> bool);
    forward!(checkpoint(lease: TaskLease, checkpoint: TaskCheckpoint) -> bool);
    forward!(
        finish(lease: TaskLease, status: TaskStatus, result: Bytes, retention: Duration) -> bool
    );
    forward!(
        cancel(id: TaskId, result: Bytes, retention: Duration, actor: Actor) -> Option<TaskStatus>
    );
    forward!(release(lease: TaskLease) -> bool);
    forward!(prune(limit: usize, grace: Duration) -> u64);
    forward!(health() -> ());
    forward!(hold_unexplained(lease: TaskLease) -> Option<u32>);
    forward!(name_census() -> Vec<NameCount>);
    forward!(status_census() -> Vec<StatusCount>);
}

impl DeadLetterStore for FailingRequeue {
    forward!(list_dead(scan: DeadLetterScan) -> Vec<StoredDeadLetter>);
    forward!(purge_dead(ids: Vec<TaskId>, actor: Actor) -> u64);

    fn requeue_dead(
        &self,
        id: TaskId,
        replacement: TaskAdmission,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        let mut left = self.1.load(Ordering::Acquire);
        let allowed = loop {
            let Some(next) = left.checked_sub(1) else {
                break false;
            };
            match self
                .1
                .compare_exchange_weak(left, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => break true,
                Err(observed) => left = observed,
            }
        };
        if !allowed {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        self.0.requeue_dead(id, replacement)
    }
}

impl CronStore for FailingRequeue {
    forward!(clock_unix_ms() -> i64);
    forward!(register_cron(schedule: CronAdmission) -> StoredCronSchedule);
    forward!(get_cron(id: CronScheduleId) -> Option<StoredCronSchedule>);
    forward!(scan_cron(request: CronScan) -> CronDue);
    forward!(advance_cron(advance: CronAdvance) -> bool);
    forward!(
        cancel_cron(
            id: CronScheduleId,
            incarnation: [u8; 16],
            retention: Duration,
            actor: Actor,
        ) -> bool
    );
    forward!(
        replace_cron(
            schedule: CronAdmission,
            incarnation: [u8; 16],
            next_due_unix_ms: Option<i64>,
        ) -> Option<StoredCronSchedule>
    );
    forward!(cron_occurrences(query: CronOccurrenceQuery) -> Vec<StoredCronOccurrence>);
    forward!(list_cron(request: CronList) -> Vec<StoredCronSchedule>);
    forward!(cron_catalog(request: CronCatalog) -> Vec<StoredCronSchedule>);
}

impl GraphStore for FailingRequeue {
    forward!(open_graph(root: TaskLease, definition: GraphDefinition) -> Option<StoredGraph>);
    forward!(append_graph_child(child: GraphChildAdmission) -> GraphAppendOutcome);
    forward!(append_graph_children(batch: GraphChildBatch) -> GraphAppendOutcome);
    forward!(seal_graph(root: TaskLease, emitted: u32) -> bool);
    forward!(checkpoint_graph_map(checkpoint: GraphMapCheckpoint) -> bool);
    forward!(begin_graph_reduce(root: TaskLease) -> bool);
    forward!(graph_progress(root: TaskLease) -> Option<GraphProgress>);
    forward!(graph_children(query: GraphChildrenQuery) -> Option<Vec<StoredGraphChild>>);
}
