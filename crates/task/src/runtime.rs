use crate::capacity::{BytePool, CapacityPool};
use crate::entry::{Entry, StoredOutcome};
use crate::graph::GraphRoot;
use crate::idempotency::IdempotencyLedger;
use crate::metrics::TaskMetrics;
use crate::result_store::ResultLedger;
use crate::runtime::cron::CronRuntime;
use crate::{
    CancelOutcome, CronPlacement, TaskId, TaskRouteAdapter, TaskSettings, TaskStatus,
    TaskSubmitError,
};
use bytes::Bytes;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex, RwLock, Weak};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

mod admission;
mod cleanup;
mod cron;
mod dispatch;
mod engine;
mod graph;
mod graph_worker;
mod metrics;
mod queues;
mod shared_pools;
mod worker;
pub(crate) use admission::{admit_encoded_root, EncodedRoot};
pub(crate) use cron::{
    admit_occurrence, announce_new_schedule, announce_owned_templates, deliver_handoff,
    initial_occurrence, send_handoff, CronAdmissionDone, CronAdmitReply, CronAdmitRequest,
    CronRecord, NewCronRecord, SeenHandoffReply, SeenHandoffRequest, SEEN_LIMIT,
};
pub(crate) use engine::run_scheduler;
use queues::{ReadyQueue, RetryQueue, ScheduledQueue};

/// 远端执行在接收侧持有的三份额度：与本机 admission 同源，随 handler 的
/// 真实寿命释放，而不是随 ask future 释放。`_inflight` 让入站远端执行进入
/// `drain_for` 的记账，否则 drain 会在 handler 仍在跑时立刻返回 Ok。
pub(crate) struct RemoteAdmission {
    pub _payload: crate::capacity::CapacityLease,
    pub _result: crate::capacity::CapacityLease,
    pub _running: OwnedSemaphorePermit,
    pub _inflight: InflightGuard,
}

/// `Entry` 之外的 inflight 记账：远端执行不创建 `Entry`，靠这个 guard
/// 与 `Entry::new` / `Drop` 用同一个计数器和 idle 通知。
pub(crate) struct InflightGuard {
    inflight: Arc<AtomicUsize>,
    idle: Arc<Notify>,
}

impl InflightGuard {
    pub fn new(inflight: Arc<AtomicUsize>, idle: Arc<Notify>) -> Self {
        inflight.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Self { inflight, idle }
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        self.inflight
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        self.idle.notify_waiters();
    }
}

pub(crate) enum Execution {
    Success(Bytes),
    Business(Bytes),
    Reduce(Bytes),
    ResultTooLarge,
    Codec,
}

pub(crate) struct RuntimeShared {
    pub settings: Arc<TaskSettings>,
    pub ready_pool: CapacityPool,
    pub scheduled_pool: CapacityPool,
    pub result_pool: CapacityPool,
    pub idempotency: Arc<IdempotencyLedger>,
    pub cron: Arc<CronRuntime>,
    pub cron_placement: Arc<dyn CronPlacement>,
    pub graph_child_payload_pool: CapacityPool,
    pub graph_child_result_pool: CapacityPool,
    pub graph_bytes_pool: BytePool,
    pub notify: Notify,
    pub idle: Arc<Notify>,
    pub inflight: Arc<AtomicUsize>,
    pub external_open: AtomicBool,
    pub draining: AtomicBool,
    pub stopping: AtomicBool,
    pub done: AtomicBool,
    pub done_notify: Notify,
    pub admission: RwLock<()>,
    ready: Mutex<ReadyQueue>,
    scheduled: Mutex<ScheduledQueue>,
    retry: Mutex<RetryQueue>,
    running: Mutex<HashMap<TaskId, Arc<Entry>>>,
    linked: Mutex<Vec<Arc<Entry>>>,
    entries: Mutex<HashMap<TaskId, Weak<Entry>>>,
    ledger: Mutex<ResultLedger>,
    graphs: Mutex<HashMap<TaskId, Arc<GraphRoot>>>,
    graph_order: Mutex<VecDeque<TaskId>>,
    pub adapter: Arc<dyn TaskRouteAdapter>,
    pub metrics: Arc<TaskMetrics>,
    /// 远端执行面的并发上限，与本机 scheduler 的 `running_concurrency` 同源：
    /// 没有它，入站 `KIND_TASK_EXECUTE` 只受 fabric 进程级 ask 槽约束，
    /// 与配置的 `tasks.concurrency` 完全脱钩。
    pub remote_running: Arc<Semaphore>,
    /// 在飞入站远端执行的 abort handle。数量受 `remote_running` 约束，
    /// 登记时顺手剔除已结束项，因此不会无界增长。
    remote_tasks: Mutex<Vec<tokio::task::AbortHandle>>,
    /// `drain_for` 记下的绝对窗口：调度器据它区分「窗口内还能跑完的定时项」
    /// 与「无论如何都跑不完、只能就地取消的定时项」。
    drain_deadline: Mutex<Option<Instant>>,
}

impl RuntimeShared {
    pub fn new(
        settings: Arc<TaskSettings>,
        adapter: Arc<dyn TaskRouteAdapter>,
        cron_placement: Arc<dyn CronPlacement>,
    ) -> Arc<Self> {
        let remote_concurrency = settings
            .remote_running_concurrency
            .unwrap_or(settings.running_concurrency);
        Arc::new(Self {
            ready_pool: CapacityPool::new(settings.ready_items, settings.ready_bytes),
            scheduled_pool: CapacityPool::new(settings.scheduled_items, settings.scheduled_bytes),
            result_pool: CapacityPool::new(settings.result_items, settings.result_bytes),
            idempotency: IdempotencyLedger::new(
                settings.idempotency_items,
                settings.idempotency_key_bytes,
            ),
            cron: CronRuntime::new(
                settings.cron_schedules,
                settings.cron_occurrences,
                settings.scheduled_bytes,
            ),
            cron_placement,
            graph_child_payload_pool: CapacityPool::new(
                settings.graph_child_items,
                settings.graph_child_payload_bytes,
            ),
            graph_child_result_pool: CapacityPool::new(
                settings.graph_child_result_items,
                settings.graph_child_result_bytes,
            ),
            graph_bytes_pool: BytePool::new(settings.graph_total_bytes),
            settings,
            notify: Notify::new(),
            idle: Arc::new(Notify::new()),
            inflight: Arc::new(AtomicUsize::new(0)),
            external_open: AtomicBool::new(true),
            draining: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            done: AtomicBool::new(false),
            done_notify: Notify::new(),
            admission: RwLock::new(()),
            ready: Mutex::new(ReadyQueue::default()),
            scheduled: Mutex::new(ScheduledQueue::default()),
            retry: Mutex::new(RetryQueue::default()),
            running: Mutex::new(HashMap::new()),
            linked: Mutex::new(Vec::new()),
            entries: Mutex::new(HashMap::new()),
            ledger: Mutex::new(ResultLedger::new()),
            graphs: Mutex::new(HashMap::new()),
            graph_order: Mutex::new(VecDeque::new()),
            adapter,
            metrics: Arc::new(TaskMetrics::default()),
            remote_running: Arc::new(Semaphore::new(remote_concurrency)),
            remote_tasks: Mutex::new(Vec::new()),
            drain_deadline: Mutex::new(None),
        })
    }

    pub(crate) fn track_remote_task(&self, handle: tokio::task::AbortHandle) {
        let mut tasks = self
            .remote_tasks
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        tasks.retain(|task| !task.is_finished());
        tasks.push(handle);
    }

    /// shutdown 的硬上界：协作取消与兜底 timeout 都指望 handler 自己让出，
    /// 这里给出无论如何都会结束在飞远端执行的那一步。
    pub(crate) fn abort_remote_tasks(&self) {
        for task in std::mem::take(
            &mut *self
                .remote_tasks
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        ) {
            task.abort();
        }
    }

    pub(crate) fn set_drain_deadline(&self, deadline: Instant) {
        *self
            .drain_deadline
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(deadline);
    }

    pub(super) fn drain_deadline(&self) -> Option<Instant> {
        *self
            .drain_deadline
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub fn register(&self, entry: &Arc<Entry>) -> Result<(), TaskSubmitError> {
        if !self
            .external_open
            .load(std::sync::atomic::Ordering::Acquire)
            || self.done.load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(TaskSubmitError::Closed);
        }
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if entries.contains_key(&entry.id) {
            return Err(TaskSubmitError::IdempotencyConflict);
        }
        entries.insert(entry.id, Arc::downgrade(entry));
        drop(entries);
        if entry.linked_cancellation().is_some() {
            self.linked
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(entry.clone());
            self.notify.notify_one();
        }
        Ok(())
    }

    pub(super) fn take_linked(&self) -> Vec<Arc<Entry>> {
        std::mem::take(
            &mut *self
                .linked
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        )
    }

    pub fn lookup(&self, id: TaskId) -> Option<Arc<Entry>> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = entries.get(&id)?.upgrade();
        if entry.is_none() {
            entries.remove(&id);
        }
        entry
    }

    pub fn cancel(&self, entry: &Arc<Entry>) -> CancelOutcome {
        let Some((_, wire)) =
            ResultLedger::prepare(entry, TaskStatus::Cancelled, StoredOutcome::Cancelled)
        else {
            let status = entry.status();
            if status == TaskStatus::Cancelled {
                self.metrics.record_cancel(false);
                return CancelOutcome::Cancelled;
            }
            self.metrics.record_cancel(true);
            return CancelOutcome::TooLate { status };
        };
        let (outcome, retention) = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancel(entry.clone(), wire, self.settings.result_ttl);
        if let Some(retention) = retention {
            self.idempotency
                .mark_terminal(entry.id, retention.generation, retention.expires);
        }
        self.metrics
            .record_cancel(matches!(outcome, CancelOutcome::TooLate { .. }));
        self.remove_waiting(entry.id);
        self.notify.notify_one();
        outcome
    }

    pub fn finish(&self, entry: Arc<Entry>, status: TaskStatus, outcome: StoredOutcome) -> bool {
        let Some((status, wire)) = ResultLedger::prepare(&entry, status, outcome) else {
            self.metrics.record_ignored(0);
            return false;
        };
        let retention = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .finish(entry.clone(), status, wire, self.settings.result_ttl);
        let Some(retention) = retention else {
            self.metrics.record_ignored(1);
            return false;
        };
        self.idempotency
            .mark_terminal(entry.id, retention.generation, retention.expires);
        self.metrics
            .record_duration(Instant::now().saturating_duration_since(entry.admitted_at));
        self.metrics.record_terminal(entry.mode, status);
        true
    }
}
