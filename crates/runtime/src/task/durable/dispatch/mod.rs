use super::held::Held;
use super::{cron, job, signals};
use crate::task::TaskFuture;
use crate::task::metrics::StorageOperation;
use crate::task::registry::Registry;
use crate::task::runtime::{InflightGuard, RuntimeShared};
use crate::task::storage::{
    MAX_STORE_CLAIM_BATCH, StoredTask, TaskLease, TaskStore, TaskStoreError,
};
use futures_util::stream::{FuturesUnordered, StreamExt};
use kxed_core::{CallFailure, FailureClass};
use lane::Lane;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

mod completion;
mod lane;

enum Completed {
    Claimed {
        lane: usize,
        limit: usize,
        memory: Vec<crate::task::capacity::ByteLease>,
        result: Result<(Vec<StoredTask>, bool), TaskStoreError>,
        started: Instant,
        _in_flight: InflightGuard,
    },
    Settled {
        id: crate::task::TaskId,
        lane: usize,
        lease: Option<TaskLease>,
        result: Result<job::Ran, TaskStoreError>,
    },
    Released(Vec<TaskLease>),
    Pruned(Result<u64, TaskStoreError>),
    Cron(Result<(), TaskStoreError>),
}

/// 字段按声明顺序析构：`pending` 先析构撤销在飞执行，`held` 再交还租约。
struct Dispatcher {
    pending: FuturesUnordered<TaskFuture<'static, Completed>>,
    held: Held,
    store: Arc<dyn TaskStore>,
    shared: Arc<RuntimeShared>,
    registry: Arc<Registry>,
    signals: Arc<signals::Signals>,
    releases: tokio_util::task::TaskTracker,
    owner: [u8; 16],
    lanes: Vec<Lane>,
    next_prune: Instant,
    pruning: bool,
    next_cron: Instant,
    cron_running: bool,
    skipped: Arc<cron::Skipped>,
    rejections: completion::Rejections,
}

/// 停止后仍驱动在飞的执行直到它们各自 release，直接丢弃会让租约空占一个租期才被接管。
pub(super) async fn run(
    store: Arc<dyn TaskStore>,
    shared: Arc<RuntimeShared>,
    registry: Arc<Registry>,
    stop: CancellationToken,
    signals: Arc<signals::Signals>,
    releases: tokio_util::task::TaskTracker,
) -> Result<(), TaskStoreError> {
    let mut dispatcher = Dispatcher {
        pending: FuturesUnordered::new(),
        held: Held::new(shared.clone(), store.clone(), releases.clone()),
        lanes: lane::lanes(&shared),
        store,
        shared,
        registry,
        signals: signals.clone(),
        releases,
        owner: *uuid::Uuid::new_v4().as_bytes(),
        next_prune: Instant::now(),
        pruning: false,
        next_cron: Instant::now(),
        cron_running: false,
        skipped: Arc::new(cron::Skipped::default()),
        rejections: completion::Rejections::default(),
    };
    loop {
        let stopping = stop.is_cancelled() || dispatcher.shared.stopping.load(Ordering::Acquire);
        if stopping && dispatcher.pending.is_empty() {
            return Ok(());
        }
        dispatcher.start_cron();
        dispatcher.start_prune();
        for lane in 0..dispatcher.lanes.len() {
            dispatcher.start_claim(lane);
        }
        let wake = dispatcher.wake();
        let completed = tokio::select! {
            biased;
            () = stop.cancelled(), if !stopping => None,
            completed = dispatcher.pending.next(), if !dispatcher.pending.is_empty() => completed,
            () = signals.admitted[0].notified() => { dispatcher.hinted(false); None },
            () = signals.admitted[1].notified() => { dispatcher.hinted(true); None },
            () = tokio::time::sleep_until(wake) => None,
        };
        if let Some(completed) = completed {
            if let Err(error) = dispatcher.complete(completed, stopping) {
                let Dispatcher { pending, held, .. } = dispatcher;
                drop(pending);
                held.release().await;
                return Err(error);
            }
        }
    }
}

impl Dispatcher {
    fn start_cron(&mut self) {
        let shared = &self.shared;
        if self.cron_running
            || !shared.settings.scheduling_enabled
            || Instant::now() < self.next_cron
        {
            return;
        }
        let admission = shared
            .admission
            .read()
            .unwrap_or_else(|error| error.into_inner());
        if shared.is_activated()
            && shared.external_open.load(Ordering::Acquire)
            && !shared.is_task_draining()
        {
            let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
            let store = self.store.clone();
            let shared = shared.clone();
            let registry = self.registry.clone();
            let signals = self.signals.clone();
            let skipped = self.skipped.clone();
            self.pending.push(Box::pin(async move {
                let _in_flight = inflight;
                Completed::Cron(cron::tick(store, shared, registry, signals, skipped).await)
            }));
            self.cron_running = true;
        }
        drop(admission);
        self.next_cron = Instant::now() + self.shared.settings.storage_poll_interval();
    }

    fn start_prune(&mut self) {
        let shared = &self.shared;
        if self.pruning
            || !(shared.settings.scheduling_enabled || shared.adapter.allows_local_execution())
            || Instant::now() < self.next_prune
            || !shared.is_activated()
            || !shared.external_open.load(Ordering::Acquire)
        {
            return;
        }
        let store = self.store.clone();
        let timeout = shared.settings.control_timeout();
        let grace = shared.settings.result_ttl;
        self.pending.push(Box::pin(async move {
            Completed::Pruned(
                tokio::time::timeout(timeout, store.prune(MAX_STORE_CLAIM_BATCH, grace))
                    .await
                    .unwrap_or(Err(TaskStoreError::Unavailable)),
            )
        }));
        self.pruning = true;
    }

    /// 只看未来的领取与 cron 时刻：已到期但没有空槽的 lane 不能让循环空转。
    fn wake(&self) -> Instant {
        let now = Instant::now();
        self.lanes
            .iter()
            .map(|lane| lane.next_claim)
            .chain(
                (!self.cron_running && self.shared.settings.scheduling_enabled)
                    .then_some(self.next_cron),
            )
            .filter(|at| *at > now)
            .fold(
                now + self.shared.settings.storage_poll_interval(),
                Instant::min,
            )
    }

    /// 接纳提示不早于 lane 的退避结束时刻，持续提交不能清掉准入拒绝与检查点失败设下的退避。
    fn hinted(&mut self, graph: bool) {
        let now = Instant::now();
        for lane in self.lanes.iter_mut().filter(|lane| lane.graph == graph) {
            lane.next_claim = lane.backoff_until.max(now);
        }
    }

    fn complete(&mut self, completed: Completed, stopping: bool) -> Result<(), TaskStoreError> {
        match completed {
            Completed::Claimed {
                lane,
                limit,
                memory,
                result,
                started,
                _in_flight,
            } => self.claimed(lane, limit, memory, result, started, stopping),
            Completed::Settled {
                id,
                lane,
                lease,
                result,
            } => {
                self.settled(id, lane, lease, result, stopping);
                Ok(())
            }
            Completed::Pruned(result) => self.pruned(result),
            Completed::Cron(result) => {
                self.cron_finished(result);
                Ok(())
            }
            Completed::Released(leases) => {
                for lease in leases {
                    self.held.forget(Some(lease));
                }
                Ok(())
            }
        }
    }

    fn pruned(&mut self, result: Result<u64, TaskStoreError>) -> Result<(), TaskStoreError> {
        if let Err(error) = result {
            self.shared
                .metrics
                .record_storage_error(StorageOperation::Prune);
            if !error.is_transient() {
                return Err(error);
            }
        }
        self.pruning = false;
        self.next_prune = match result {
            Ok(pruned) if pruned == MAX_STORE_CLAIM_BATCH as u64 => Instant::now(),
            Ok(_) => {
                Instant::now()
                    + self
                        .shared
                        .settings
                        .result_ttl
                        .min(std::time::Duration::from_secs(60))
            }
            Err(_) => Instant::now() + self.shared.settings.storage_retry_backoff(),
        };
        Ok(())
    }

    fn cron_finished(&mut self, result: Result<(), TaskStoreError>) {
        self.cron_running = false;
        let settings = &self.shared.settings;
        self.next_cron = Instant::now() + settings.storage_poll_interval();
        let Err(error) = result else {
            return;
        };
        self.shared
            .metrics
            .record_storage_error(StorageOperation::Cron);
        self.next_cron = Instant::now()
            + if error.class() != FailureClass::Settled {
                settings.storage_retry_backoff()
            } else {
                // 能读出 (id, incarnation) 的损坏行已由 store 按行上报；到这里的错误定位不到单条计划，本机 Cron 按租期退避后重扫。
                tracing::error!(%error, "Cron scan failed on a non-transient storage error; Cron occurrences on this process pause for one storage lease");
                settings.storage_lease_duration
            };
    }
}
