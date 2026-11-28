use super::LossyStore;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery, CronScan,
    CronStore, DeadLetterScan, DeadLetterStore, GraphAppendOutcome, GraphChildAdmission,
    GraphChildBatch, GraphChildrenQuery, GraphDefinition, GraphMapCheckpoint, GraphProgress,
    GraphStore, StoredCronOccurrence, StoredCronSchedule, StoredDeadLetter, StoredGraph,
    StoredGraphChild, TaskAdmission, TaskLease, TaskStoreError,
};
use kxed_runtime::task::{CronScheduleId, TaskFuture, TaskId};
use std::time::Duration;

impl CronStore for LossyStore {
    fn clock_unix_ms(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        self.inner.clock_unix_ms()
    }
    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>> {
        self.inner.register_cron(schedule)
    }
    fn get_cron(
        &self,
        id: CronScheduleId,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        self.inner.get_cron(id)
    }
    fn scan_cron(&self, request: CronScan) -> TaskFuture<'_, Result<CronDue, TaskStoreError>> {
        self.inner.scan_cron(request)
    }
    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.advance_cron(advance)
    }
    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.cancel_cron(id, incarnation, retention, actor)
    }
    fn replace_cron(
        &self,
        schedule: CronAdmission,
        incarnation: [u8; 16],
        next_due_unix_ms: Option<i64>,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        self.inner
            .replace_cron(schedule, incarnation, next_due_unix_ms)
    }
    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>> {
        self.inner.cron_occurrences(query)
    }
    fn list_cron(
        &self,
        request: CronList,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        self.inner.list_cron(request)
    }
    fn cron_catalog(
        &self,
        request: CronCatalog,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        self.inner.cron_catalog(request)
    }
    fn latest_cron_occurrence(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
    ) -> TaskFuture<'_, Result<Option<StoredCronOccurrence>, TaskStoreError>> {
        self.inner.latest_cron_occurrence(id, incarnation)
    }
}

impl GraphStore for LossyStore {
    fn open_graph(
        &self,
        root: TaskLease,
        definition: GraphDefinition,
    ) -> TaskFuture<'_, Result<Option<StoredGraph>, TaskStoreError>> {
        self.inner.open_graph(root, definition)
    }
    fn append_graph_child(
        &self,
        child: GraphChildAdmission,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>> {
        self.inner.append_graph_child(child)
    }
    fn append_graph_children(
        &self,
        batch: GraphChildBatch,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>> {
        self.inner.append_graph_children(batch)
    }
    fn seal_graph(
        &self,
        root: TaskLease,
        emitted: u32,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.seal_graph(root, emitted)
    }
    fn checkpoint_graph_map(
        &self,
        checkpoint: GraphMapCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.checkpoint_graph_map(checkpoint)
    }
    fn begin_graph_reduce(&self, root: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.begin_graph_reduce(root)
    }
    fn graph_progress(
        &self,
        root: TaskLease,
    ) -> TaskFuture<'_, Result<Option<GraphProgress>, TaskStoreError>> {
        self.inner.graph_progress(root)
    }
    fn graph_children(
        &self,
        query: GraphChildrenQuery,
    ) -> TaskFuture<'_, Result<Option<Vec<StoredGraphChild>>, TaskStoreError>> {
        self.inner.graph_children(query)
    }
}

impl DeadLetterStore for LossyStore {
    fn list_dead(
        &self,
        scan: DeadLetterScan,
    ) -> TaskFuture<'_, Result<Vec<StoredDeadLetter>, TaskStoreError>> {
        self.inner.list_dead(scan)
    }
    fn requeue_dead(
        &self,
        id: TaskId,
        replacement: TaskAdmission,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.requeue_dead(id, replacement)
    }
    fn purge_dead(
        &self,
        ids: Vec<TaskId>,
        actor: Actor,
    ) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        self.inner.purge_dead(ids, actor)
    }
}
