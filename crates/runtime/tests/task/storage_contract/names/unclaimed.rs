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
use std::sync::Arc;
use std::time::Duration;

/// 只接纳不领取的存储包装，用于将未结束记录留在存储中；第二个字段为 `status_census` 注入固定延迟以模拟慢扫描。
pub struct Unclaimed(pub Arc<dyn TaskStore>, pub Duration);

macro_rules! forward {
    ($method:ident($($arg:ident: $ty:ty),* $(,)?) -> $output:ty) => {
        fn $method(&self, $($arg: $ty),*) -> TaskFuture<'_, Result<$output, TaskStoreError>> {
            self.0.$method($($arg),*)
        }
    };
}

impl TaskStore for Unclaimed {
    fn claim(&self, _: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn claim_rounds(&self, _: TaskClaim) -> TaskFuture<'_, Result<ClaimedTasks, TaskStoreError>> {
        Box::pin(async { Ok(ClaimedTasks::default()) })
    }
    forward!(admit(task: TaskAdmission) -> TaskId);
    forward!(get(id: TaskId) -> Option<StoredTask>);
    forward!(inspect(id: TaskId) -> Inspection);
    forward!(observe_lease(lease: TaskLease) -> Option<TaskLeaseSnapshot>);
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
    forward!(clock() -> i64);
    forward!(name_census() -> Vec<NameCount>);
    fn status_census(&self) -> TaskFuture<'_, Result<Vec<StatusCount>, TaskStoreError>> {
        Box::pin(async {
            tokio::time::sleep(self.1).await;
            self.0.status_census().await
        })
    }
}

impl CronStore for Unclaimed {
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

impl DeadLetterStore for Unclaimed {
    forward!(list_dead(scan: DeadLetterScan) -> Vec<StoredDeadLetter>);
    forward!(requeue_dead(id: TaskId, replacement: TaskAdmission) -> bool);
    forward!(purge_dead(ids: Vec<TaskId>, actor: Actor) -> u64);
}

impl GraphStore for Unclaimed {
    forward!(open_graph(root: TaskLease, definition: GraphDefinition) -> Option<StoredGraph>);
    forward!(append_graph_child(child: GraphChildAdmission) -> GraphAppendOutcome);
    forward!(append_graph_children(batch: GraphChildBatch) -> GraphAppendOutcome);
    forward!(seal_graph(root: TaskLease, emitted: u32) -> bool);
    forward!(checkpoint_graph_map(checkpoint: GraphMapCheckpoint) -> bool);
    forward!(begin_graph_reduce(root: TaskLease) -> bool);
    forward!(graph_progress(root: TaskLease) -> Option<GraphProgress>);
    forward!(graph_children(query: GraphChildrenQuery) -> Option<Vec<StoredGraphChild>>);
}
