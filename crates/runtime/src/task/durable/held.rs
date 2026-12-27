use super::failure;
use crate::task::runtime::{InflightGuard, RuntimeShared};
use crate::task::storage::{TaskLease, TaskStore};
use futures_util::stream::{self, StreamExt};
use std::future::Future;
use std::sync::Arc;
use tokio_util::task::TaskTracker;

pub(super) const RELEASE_CONCURRENCY: usize = 8;

/// dispatcher 已领取但尚未结算或释放的租约集合；异常退出或停机取消时统一交还，避免记录空占整个租期。
pub(super) struct Held {
    shared: Arc<RuntimeShared>,
    store: Arc<dyn TaskStore>,
    leases: Vec<TaskLease>,
    /// 析构时的交还登记在这里，shutdown 等它们结束后才让调用方关闭存储。
    releases: TaskTracker,
}

impl Held {
    pub fn new(
        shared: Arc<RuntimeShared>,
        store: Arc<dyn TaskStore>,
        releases: TaskTracker,
    ) -> Self {
        Self {
            shared,
            store,
            leases: Vec::new(),
            releases,
        }
    }

    pub fn hold(&mut self, lease: Option<TaskLease>) {
        self.leases.extend(lease);
    }

    pub fn forget(&mut self, lease: Option<TaskLease>) {
        if let Some(index) =
            lease.and_then(|lease| self.leases.iter().position(|held| *held == lease))
        {
            self.leases.swap_remove(index);
        }
    }

    /// 调用方先丢弃在飞执行（撤销本地租约并取消 entry），再调用这里交还它们领到的租约。
    pub async fn release(mut self) {
        let leases = std::mem::take(&mut self.leases);
        release_all(&self.shared, &*self.store, leases).await;
    }

    /// 登记后异步并发交还租约并在完成前计入 inflight，确保 `drain_for` 返回前排空期间到达的租约均已交还。
    pub fn release_later(
        &mut self,
        leases: Vec<TaskLease>,
    ) -> impl Future<Output = Vec<TaskLease>> + Send + 'static {
        self.leases.extend(leases.iter().copied());
        let (shared, store) = (self.shared.clone(), self.store.clone());
        let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
        async move {
            let _in_flight = inflight;
            release_all(&shared, &*store, leases.clone()).await;
            leases
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let leases = std::mem::take(&mut self.leases);
        if leases.is_empty() {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (shared, store) = (self.shared.clone(), self.store.clone());
            let release = async move { release_all(&shared, &*store, leases).await };
            self.releases.spawn_on(release, &runtime);
        }
    }
}

/// 有界并发交还租约，避免存储恢复或停机排空期间瞬间打满连接池；每次 release 受 `control_timeout` 约束。
pub(super) async fn release_all(
    shared: &RuntimeShared,
    store: &dyn TaskStore,
    leases: Vec<TaskLease>,
) {
    stream::iter(leases)
        .map(|lease| failure::release(shared, store, lease))
        .buffer_unordered(RELEASE_CONCURRENCY)
        .for_each(|()| std::future::ready(()))
        .await;
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::task::storage::{
        ClaimedTasks, ControlRow, CronAdmission, CronAdvance, CronCatalog, CronDue, CronList,
        CronOccurrenceQuery, CronScan, CronStore, DeadLetterScan, DeadLetterStore,
        GraphAppendOutcome, GraphChildAdmission, GraphChildBatch, GraphChildrenQuery,
        GraphDefinition, GraphMapCheckpoint, GraphProgress, GraphStore, Inspection, NameCount,
        StatusCount, StoredCronOccurrence, StoredCronSchedule, StoredDeadLetter, StoredGraph,
        StoredGraphChild, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLeaseSnapshot,
        TaskStoreError,
    };
    use crate::task::{
        CronScheduleId, InstalledTaskAdapter, LocalCronPlacement, TaskFuture, TaskId, TaskSettings,
        TaskStatus,
    };
    use bytes::Bytes;
    use kxed_core::audit::Actor;
    use std::collections::HashSet;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::Notify;

    pub(in crate::task::durable) struct MockReleaseStore {
        pub claim_gate: Option<Arc<Notify>>,
        pub claim_entered: Option<Arc<Notify>>,
        pub claim_result: Mutex<Option<Result<ClaimedTasks, TaskStoreError>>>,
        pub release_delay: Duration,
        pub released: Mutex<Vec<TaskLease>>,
        pub active_releases: AtomicUsize,
        pub max_active_releases: AtomicUsize,
    }

    impl MockReleaseStore {
        pub fn new(release_delay: Duration) -> Self {
            Self {
                claim_gate: None,
                claim_entered: None,
                claim_result: Mutex::new(None),
                release_delay,
                released: Mutex::new(Vec::new()),
                active_releases: AtomicUsize::new(0),
                max_active_releases: AtomicUsize::new(0),
            }
        }

        pub fn released_ids(&self) -> HashSet<TaskId> {
            self.released
                .lock()
                .unwrap()
                .iter()
                .map(|lease| lease.id)
                .collect()
        }
    }

    macro_rules! stub_store {
        ($($name:ident($($ty:ty),* $(,)?) -> $ret:ty;)*) => {
            $(
                fn $name(&self, $(_: $ty),*) -> TaskFuture<'_, Result<$ret, TaskStoreError>> {
                    unimplemented!()
                }
            )*
        };
    }

    impl TaskStore for MockReleaseStore {
        fn claim_rounds(
            &self,
            _request: TaskClaim,
        ) -> TaskFuture<'_, Result<ClaimedTasks, TaskStoreError>> {
            Box::pin(async move {
                if let Some(entered) = &self.claim_entered {
                    entered.notify_one();
                }
                if let Some(gate) = &self.claim_gate {
                    gate.notified().await;
                }
                self.claim_result
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap_or_else(|| Ok(ClaimedTasks::default()))
            })
        }

        fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
            Box::pin(async move {
                let active = self.active_releases.fetch_add(1, Ordering::AcqRel) + 1;
                self.max_active_releases.fetch_max(active, Ordering::AcqRel);
                tokio::time::sleep(self.release_delay).await;
                self.active_releases.fetch_sub(1, Ordering::AcqRel);
                self.released.lock().unwrap().push(lease);
                Ok(true)
            })
        }

        stub_store! {
            admit(TaskAdmission) -> TaskId;
            get(TaskId) -> Option<StoredTask>;
            inspect(TaskId) -> Inspection;
            observe_lease(TaskLease) -> Option<TaskLeaseSnapshot>;
            claim(TaskClaim) -> Vec<StoredTask>;
            renew(TaskLease, Duration) -> bool;
            checkpoint(TaskLease, TaskCheckpoint) -> bool;
            finish(TaskLease, TaskStatus, Bytes, Duration) -> bool;
            cancel(TaskId, Bytes, Duration, Actor) -> Option<TaskStatus>;
            prune(usize, Duration) -> u64;
            health() -> ();
            hold_unexplained(TaskLease) -> Option<u32>;
            clock() -> i64;
            status_census() -> Vec<StatusCount>;
            name_census() -> Vec<NameCount>;
            control_rows() -> Vec<ControlRow>;
        }
    }

    impl CronStore for MockReleaseStore {
        stub_store! {
            clock_unix_ms() -> i64;
            register_cron(CronAdmission) -> StoredCronSchedule;
            get_cron(CronScheduleId) -> Option<StoredCronSchedule>;
            scan_cron(CronScan) -> CronDue;
            advance_cron(CronAdvance) -> bool;
            cancel_cron(CronScheduleId, [u8; 16], Duration, Actor) -> bool;
            replace_cron(CronAdmission, [u8; 16], Option<i64>) -> Option<StoredCronSchedule>;
            cron_occurrences(CronOccurrenceQuery) -> Vec<StoredCronOccurrence>;
            list_cron(CronList) -> Vec<StoredCronSchedule>;
            cron_catalog(CronCatalog) -> Vec<StoredCronSchedule>;
        }
    }

    impl DeadLetterStore for MockReleaseStore {
        stub_store! {
            list_dead(DeadLetterScan) -> Vec<StoredDeadLetter>;
            requeue_dead(TaskId, TaskAdmission) -> bool;
            purge_dead(Vec<TaskId>, Actor) -> u64;
        }
    }

    impl GraphStore for MockReleaseStore {
        stub_store! {
            open_graph(TaskLease, GraphDefinition) -> Option<StoredGraph>;
            append_graph_child(GraphChildAdmission) -> GraphAppendOutcome;
            append_graph_children(GraphChildBatch) -> GraphAppendOutcome;
            seal_graph(TaskLease, u32) -> bool;
            checkpoint_graph_map(GraphMapCheckpoint) -> bool;
            begin_graph_reduce(TaskLease) -> bool;
            graph_progress(TaskLease) -> Option<GraphProgress>;
            graph_children(GraphChildrenQuery) -> Option<Vec<StoredGraphChild>>;
        }
    }

    pub(in crate::task::durable) fn test_shared(control_timeout: Duration) -> Arc<RuntimeShared> {
        let settings = Arc::new(TaskSettings {
            control_timeout: Some(control_timeout),
            ..TaskSettings::default()
        });
        RuntimeShared::new(
            settings,
            InstalledTaskAdapter::local().inner(),
            Arc::new(LocalCronPlacement),
            Default::default(),
        )
    }

    pub(in crate::task::durable) fn test_lease(index: u64) -> TaskLease {
        TaskLease {
            id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
            incarnation: [2; 16],
            owner: [1; 16],
            generation: index + 1,
        }
    }

    #[tokio::test]
    async fn release_all_bounds_in_flight_concurrency() {
        let shared = test_shared(Duration::from_secs(2));
        let mock = Arc::new(MockReleaseStore::new(Duration::from_millis(20)));
        let store: Arc<dyn TaskStore> = mock.clone();
        let leases: Vec<_> = (0..24).map(test_lease).collect();
        let expected: HashSet<_> = leases.iter().map(|lease| lease.id).collect();

        let mut held = Held::new(shared, store, TaskTracker::new());
        for lease in leases {
            held.hold(Some(lease));
        }
        held.release().await;

        assert_eq!(mock.released_ids(), expected);
        let max_active = mock.max_active_releases.load(Ordering::Acquire);
        assert!(
            max_active > 1 && max_active <= RELEASE_CONCURRENCY,
            "expected bounded concurrent release in 2..={RELEASE_CONCURRENCY}, got {max_active}"
        );
    }
}
