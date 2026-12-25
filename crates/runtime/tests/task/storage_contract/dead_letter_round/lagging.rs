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

/// 存储时钟比应用主机慢第二个字段的毫秒数：`clock` 与死信时刻一起减去它，游标里的时刻传给内层前换算回真实值。
pub struct Lagging(pub Arc<dyn TaskStore>, pub i64);

macro_rules! forward {
    ($method:ident($($arg:ident: $ty:ty),* $(,)?) -> $output:ty) => {
        fn $method(&self, $($arg: $ty),*) -> TaskFuture<'_, Result<$output, TaskStoreError>> {
            self.0.$method($($arg),*)
        }
    };
}

impl TaskStore for Lagging {
    fn clock(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        Box::pin(async move { Ok(self.0.clock().await? - self.1) })
    }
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

impl DeadLetterStore for Lagging {
    fn list_dead(
        &self,
        mut scan: DeadLetterScan,
    ) -> TaskFuture<'_, Result<Vec<StoredDeadLetter>, TaskStoreError>> {
        if let Some(after) = &mut scan.after {
            after.dead_unix_ms += self.1;
        }
        Box::pin(async move {
            let mut letters = self.0.list_dead(scan).await?;
            for letter in &mut letters {
                letter.dead_unix_ms -= self.1;
            }
            Ok(letters)
        })
    }
    forward!(requeue_dead(id: TaskId, replacement: TaskAdmission) -> bool);
    forward!(purge_dead(ids: Vec<TaskId>, actor: Actor) -> u64);
}

impl CronStore for Lagging {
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

impl GraphStore for Lagging {
    forward!(open_graph(root: TaskLease, definition: GraphDefinition) -> Option<StoredGraph>);
    forward!(append_graph_child(child: GraphChildAdmission) -> GraphAppendOutcome);
    forward!(append_graph_children(batch: GraphChildBatch) -> GraphAppendOutcome);
    forward!(seal_graph(root: TaskLease, emitted: u32) -> bool);
    forward!(checkpoint_graph_map(checkpoint: GraphMapCheckpoint) -> bool);
    forward!(begin_graph_reduce(root: TaskLease) -> bool);
    forward!(graph_progress(root: TaskLease) -> Option<GraphProgress>);
    forward!(graph_children(query: GraphChildrenQuery) -> Option<Vec<StoredGraphChild>>);
}
