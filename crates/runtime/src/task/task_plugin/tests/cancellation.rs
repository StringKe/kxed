use crate::task::storage::{
    ClaimedTasks, ControlRow, CronAdmission, CronAdvance, CronCatalog, CronDue, CronList,
    CronOccurrenceQuery, CronScan, CronStore, DeadLetterScan, DeadLetterStore, GraphAppendOutcome,
    GraphChildAdmission, GraphChildBatch, GraphChildrenQuery, GraphDefinition, GraphMapCheckpoint,
    GraphProgress, GraphStore, Inspection, NameCount, SqlTaskStore, SqlTaskStoreConfig,
    StatusCount, StoredCronOccurrence, StoredCronSchedule, StoredDeadLetter, StoredGraph,
    StoredGraphChild, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease,
    TaskLeaseSnapshot, TaskStore, TaskStoreError,
};
use crate::task::{CronScheduleId, TaskFuture, TaskId, TaskPlugin, TaskSettings, TaskStatus};
use bytes::Bytes;
use kxed_core::ConfigLoader;
use kxed_core::audit::Actor;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_DEADLINE, UNTESTED_LEASE};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Default)]
struct ReadProbe {
    entered: Notify,
    release: Notify,
    dropped: AtomicBool,
}

struct ReadGuard<'a>(&'a ReadProbe);

impl Drop for ReadGuard<'_> {
    fn drop(&mut self) {
        self.0.dropped.store(true, Ordering::Release);
    }
}

impl ReadProbe {
    async fn read<T>(&self) -> Result<Vec<T>, TaskStoreError> {
        let _guard = ReadGuard(self);
        self.entered.notify_one();
        self.release.notified().await;
        Ok(Vec::new())
    }
}

struct WaitingStore {
    inner: SqlTaskStore,
    census: Arc<ReadProbe>,
    control: Arc<ReadProbe>,
}

macro_rules! forward {
    ($method:ident($($arg:ident: $ty:ty),* $(,)?) -> $output:ty) => {
        fn $method(&self, $($arg: $ty),*) -> TaskFuture<'_, Result<$output, TaskStoreError>> {
            self.inner.$method($($arg),*)
        }
    };
}

impl TaskStore for WaitingStore {
    fn name_census(&self) -> TaskFuture<'_, Result<Vec<NameCount>, TaskStoreError>> {
        Box::pin(self.census.read())
    }

    fn control_rows(&self) -> TaskFuture<'_, Result<Vec<ControlRow>, TaskStoreError>> {
        Box::pin(self.control.read())
    }

    forward!(admit(task: TaskAdmission) -> TaskId);
    forward!(get(id: TaskId) -> Option<StoredTask>);
    forward!(inspect(id: TaskId) -> Inspection);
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
    forward!(clock() -> i64);
    forward!(status_census() -> Vec<StatusCount>);
}

impl CronStore for WaitingStore {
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

impl DeadLetterStore for WaitingStore {
    forward!(list_dead(scan: DeadLetterScan) -> Vec<StoredDeadLetter>);
    forward!(requeue_dead(id: TaskId, replacement: TaskAdmission) -> bool);
    forward!(purge_dead(ids: Vec<TaskId>, actor: Actor) -> u64);
}

impl GraphStore for WaitingStore {
    forward!(open_graph(root: TaskLease, definition: GraphDefinition) -> Option<StoredGraph>);
    forward!(append_graph_child(child: GraphChildAdmission) -> GraphAppendOutcome);
    forward!(append_graph_children(batch: GraphChildBatch) -> GraphAppendOutcome);
    forward!(seal_graph(root: TaskLease, emitted: u32) -> bool);
    forward!(checkpoint_graph_map(checkpoint: GraphMapCheckpoint) -> bool);
    forward!(begin_graph_reduce(root: TaskLease) -> bool);
    forward!(graph_progress(root: TaskLease) -> Option<GraphProgress>);
    forward!(graph_children(query: GraphChildrenQuery) -> Option<Vec<StoredGraphChild>>);
}

#[tokio::test]
async fn cancelling_start_joins_the_control_read_before_shutdown_returns() {
    const SHUTDOWN_WINDOW: Duration = Duration::from_secs(2);
    let config = SqlTaskStoreConfig {
        url: "sqlite::memory:".to_owned().into(),
        ..Default::default()
    };
    let inner = SqlTaskStore::connect(&config).await.unwrap();
    let census = Arc::new(ReadProbe::default());
    let control = Arc::new(ReadProbe::default());
    let store = Arc::new(WaitingStore {
        inner,
        census: census.clone(),
        control: control.clone(),
    });
    let settings = TaskSettings {
        control_timeout: Some(UNTESTED_DEADLINE),
        storage_lease_duration: UNTESTED_LEASE,
        storage_startup_timeout: UNTESTED_DEADLINE,
        ..Default::default()
    };
    settings.validate_durable().unwrap();
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(SHUTDOWN_WINDOW);
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager
        .register(TaskPlugin::new(settings).with_storage(store))
        .unwrap();
    let mut boot = Box::pin(manager.boot());
    tokio::time::timeout(EVENT_LIMIT, async {
        tokio::select! {
            result = &mut boot => panic!("boot completed before both reads were blocked: {result:?}"),
            () = async {
                census.entered.notified().await;
                control.entered.notified().await;
            } => {}
        }
    })
    .await
    .expect("both storage reads must enter before cancelling boot");
    drop(boot);
    assert!(census.dropped.load(Ordering::Acquire));
    tokio::time::timeout(EVENT_LIMIT, manager.shutdown())
        .await
        .expect("shutdown must finish")
        .unwrap();
    assert!(
        control.dropped.load(Ordering::Acquire),
        "the Task control_rows future survived PluginManager::shutdown after start cancellation"
    );
}
