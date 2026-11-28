use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery, CronScan,
    CronStore, DeadLetterScan, DeadLetterStore, GraphAppendOutcome, GraphChildAdmission,
    GraphChildBatch, GraphChildrenQuery, GraphDefinition, GraphMapCheckpoint, GraphProgress,
    GraphStore, Inspection, StoredCronOccurrence, StoredCronSchedule, StoredDeadLetter,
    StoredGraph, StoredGraphChild, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease,
    TaskLeaseSnapshot, TaskStore, TaskStoreError,
};
use kxed_runtime::task::{CronScheduleId, TaskFuture, TaskId, TaskStatus};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

tokio::task_local! {
    static LANE: Lane;
}

pub(super) enum Event {
    Parked(usize, oneshot::Sender<()>),
    Finished,
}

#[derive(Clone)]
pub(super) struct Lane {
    pub pid: usize,
    pub events: mpsc::UnboundedSender<Event>,
}

/// panic 也要通知调度方，否则调度方会一直等这个进程停在下一次存储调用。
struct Finish(mpsc::UnboundedSender<Event>);

impl Drop for Finish {
    fn drop(&mut self) {
        let _ = self.0.send(Event::Finished);
    }
}

pub(super) async fn run_as<T>(lane: Lane, work: impl std::future::Future<Output = T>) -> T {
    let _finish = Finish(lane.events.clone());
    LANE.scope(lane, work).await
}

/// 模型进程内的计划读写先停下等待调度方放行，放行顺序即存储端的执行顺序；其余调用直通。
pub(super) struct GateStore {
    inner: Arc<dyn TaskStore>,
    pub log: Mutex<Vec<usize>>,
}

impl GateStore {
    pub fn new(inner: Arc<dyn TaskStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            log: Mutex::new(Vec::new()),
        })
    }

    async fn gate(&self) {
        let Ok(lane) = LANE.try_with(Lane::clone) else {
            return;
        };
        let (resume, parked) = oneshot::channel();
        lane.events.send(Event::Parked(lane.pid, resume)).unwrap();
        parked.await.unwrap();
        self.log.lock().unwrap().push(lane.pid);
    }
}

impl CronStore for GateStore {
    fn clock_unix_ms(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        self.inner.clock_unix_ms()
    }
    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>> {
        Box::pin(async move {
            self.gate().await;
            self.inner.register_cron(schedule).await
        })
    }
    fn get_cron(
        &self,
        id: CronScheduleId,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            self.gate().await;
            self.inner.get_cron(id).await
        })
    }
    fn scan_cron(&self, request: CronScan) -> TaskFuture<'_, Result<CronDue, TaskStoreError>> {
        self.inner.scan_cron(request)
    }
    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            self.gate().await;
            self.inner.advance_cron(advance).await
        })
    }
    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            self.gate().await;
            self.inner
                .cancel_cron(id, incarnation, retention, actor)
                .await
        })
    }
    fn replace_cron(
        &self,
        schedule: CronAdmission,
        incarnation: [u8; 16],
        next_due_unix_ms: Option<i64>,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            self.gate().await;
            self.inner
                .replace_cron(schedule, incarnation, next_due_unix_ms)
                .await
        })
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
}

impl GraphStore for GateStore {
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

impl TaskStore for GateStore {
    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        self.inner.admit(task)
    }
    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>> {
        self.inner.get(id)
    }
    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Inspection, TaskStoreError>> {
        self.inner.inspect(id)
    }
    fn observe_lease(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<TaskLeaseSnapshot>, TaskStoreError>> {
        self.inner.observe_lease(lease)
    }
    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        self.inner.claim(request)
    }
    fn renew(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.renew(lease, duration)
    }
    fn checkpoint(
        &self,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.checkpoint(lease, checkpoint)
    }
    fn finish(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.finish(lease, status, result, retention)
    }
    fn cancel(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        self.inner.cancel(id, result, retention, actor)
    }
    fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.release(lease)
    }
    fn prune(&self, limit: usize, grace: Duration) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        self.inner.prune(limit, grace)
    }
    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        self.inner.health()
    }
    fn hold_unexplained(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<u32>, TaskStoreError>> {
        self.inner.hold_unexplained(lease)
    }
    fn clock(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        self.inner.clock()
    }
    fn name_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<kxed_runtime::task::storage::NameCount>, TaskStoreError>> {
        self.inner.name_census()
    }
    fn status_census(
        &self,
    ) -> TaskFuture<'_, Result<Vec<kxed_runtime::task::storage::StatusCount>, TaskStoreError>> {
        self.inner.status_census()
    }
}

impl DeadLetterStore for GateStore {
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
