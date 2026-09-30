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
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

mod admission;
mod cleanup;
mod cron;
mod deadline;
mod engine;
mod execution;
mod graph;
mod janitor;
mod metrics;
mod queues;
mod scheduler;
mod shared_pools;
pub(crate) use admission::{admit_encoded_root, EncodedRoot};
pub(crate) use cron::{
    admit_occurrence, announce_new_schedule, announce_owned_templates, deliver_handoff,
    initial_occurrence, send_handoff, CronAdmissionDone, CronAdmitReply, CronAdmitRequest,
    CronRecord, NewCronRecord, SeenHandoffReply, SeenHandoffRequest, SEEN_LIMIT,
};
pub(crate) use deadline::{deadline_after, run_before_deadline, RESULT_POLL_LIMIT};
use execution::RemoteTasks;
use janitor::Janitor;
use queues::{ReadyQueue, RetryQueue, ScheduledQueue};
pub(crate) use scheduler::run_scheduler;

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
    pub app: kxed_core::AppCtx,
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
    /// 全图 Active 之前不接纳业务：绑定后 `is_activated` 跟随 plugin 图，
    /// 未绑定的 standalone `TaskService` 恒为已激活。
    pub activation: OnceLock<kxed_core::plugin::PluginActivation>,
    pub external_open: AtomicBool,
    pub draining: AtomicBool,
    /// drain 或停机开始时取消：lane 不再等已放弃的后台领取，它也不计入 inflight。
    pub drain_started: tokio_util::sync::CancellationToken,
    /// `shutdown_for` 发起的正常停止；退出 guard 靠它区分「被要求停」与
    /// 「自己死了」，只有后者需要就地把未结算的 Task 落成 `Lost`。
    pub shutdown_requested: AtomicBool,
    pub stopping: AtomicBool,
    /// 与 `stopping` 同时取消；持久租约以它为父 token，等待中的执行立即走到 release。
    pub lease_stop: tokio_util::sync::CancellationToken,
    pub owner_failed: AtomicBool,
    pub done: AtomicBool,
    pub done_notify: Notify,
    pub janitor: Janitor,
    pub admission: RwLock<()>,
    ready: Mutex<ReadyQueue>,
    scheduled: Mutex<ScheduledQueue>,
    retry: Mutex<RetryQueue>,
    running: Mutex<HashMap<TaskId, Arc<Entry>>>,
    /// `pop_due` 之后、进入 ready 之前的那一个 entry。它此刻只被 engine 的
    /// promotion future 持有，不在任何队列里；没有这份登记，owner 故障时
    /// 退出 guard 扫不到它，`result()` 会永远挂着。
    promoting: Mutex<Option<Arc<Entry>>>,
    linked: Mutex<Vec<Arc<Entry>>>,
    entries: Mutex<HashMap<TaskId, Weak<Entry>>>,
    ledger: Mutex<ResultLedger>,
    graphs: Mutex<HashMap<TaskId, Arc<GraphRoot>>>,
    graph_order: Mutex<VecDeque<TaskId>>,
    pub adapter: Arc<dyn TaskRouteAdapter>,
    pub metrics: Arc<TaskMetrics>,
    /// 远端执行面的并发上限，默认与 `running_concurrency` 同源，否则入站执行只受 fabric 的 ask 槽约束。
    pub remote_running: Arc<Semaphore>,
    /// 入站 Result long poll 的并发上限，远低于 fabric 的 session ask 槽。
    pub result_polls: Arc<Semaphore>,
    local_running: Arc<Semaphore>,
    pub remote_tasks: RemoteTasks,
    /// `drain_for` 记下的绝对窗口：调度器据它区分「窗口内还能跑完的定时项」
    /// 与「无论如何都跑不完、只能就地取消的定时项」。
    drain_deadline: Mutex<Option<Instant>>,
}

impl RuntimeShared {
    pub fn new(
        settings: Arc<TaskSettings>,
        adapter: Arc<dyn TaskRouteAdapter>,
        cron_placement: Arc<dyn CronPlacement>,
        state: kxed_core::plugin::AppState,
    ) -> Arc<Self> {
        let remote_concurrency = settings
            .remote_running_concurrency
            .unwrap_or(settings.running_concurrency);
        Arc::new(Self {
            app: kxed_core::AppCtx::new(state),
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
            local_running: Arc::new(Semaphore::new(settings.running_concurrency)),
            settings,
            notify: Notify::new(),
            idle: Arc::new(Notify::new()),
            inflight: Arc::new(AtomicUsize::new(0)),
            activation: OnceLock::new(),
            external_open: AtomicBool::new(true),
            draining: AtomicBool::new(false),
            drain_started: tokio_util::sync::CancellationToken::new(),
            shutdown_requested: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            lease_stop: tokio_util::sync::CancellationToken::new(),
            owner_failed: AtomicBool::new(false),
            done: AtomicBool::new(false),
            done_notify: Notify::new(),
            janitor: Janitor::new(),
            admission: RwLock::new(()),
            ready: Mutex::new(ReadyQueue::default()),
            scheduled: Mutex::new(ScheduledQueue::default()),
            retry: Mutex::new(RetryQueue::default()),
            running: Mutex::new(HashMap::new()),
            promoting: Mutex::new(None),
            linked: Mutex::new(Vec::new()),
            entries: Mutex::new(HashMap::new()),
            ledger: Mutex::new(ResultLedger::new()),
            graphs: Mutex::new(HashMap::new()),
            graph_order: Mutex::new(VecDeque::new()),
            adapter,
            metrics: Arc::new(TaskMetrics::default()),
            remote_running: Arc::new(Semaphore::new(remote_concurrency)),
            result_polls: Arc::new(Semaphore::new(RESULT_POLL_LIMIT)),
            remote_tasks: RemoteTasks::default(),
            drain_deadline: Mutex::new(None),
        })
    }

    /// 启动屏障判据。未绑定 activation 的 standalone service 直接视为已激活，
    /// 否则不经 plugin 图组装的 `TaskService` 会永远拒绝业务。
    pub(crate) fn is_activated(&self) -> bool {
        self.activation
            .get()
            .is_none_or(kxed_core::plugin::PluginActivation::is_active)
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
        self.clear_promoting(entry.id);
        let Some((_, wire)) =
            ResultLedger::prepare(entry, TaskStatus::Cancelled, StoredOutcome::Cancelled)
        else {
            let status = entry.status();
            if status == TaskStatus::Cancelled {
                return CancelOutcome::Cancelled;
            }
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
            if entry.durable.is_none() {
                self.record_settled(entry, TaskStatus::Cancelled);
            }
        }
        self.remove_waiting(entry.id);
        self.notify.notify_one();
        outcome
    }

    pub fn finish(&self, entry: Arc<Entry>, status: TaskStatus, outcome: StoredOutcome) -> bool {
        self.clear_promoting(entry.id);
        let Some((status, wire)) = ResultLedger::prepare(&entry, status, outcome) else {
            self.metrics.record_ignored(0);
            return false;
        };
        // 持久结果在提交确认前占用本机容量，数据库 retention 从提交时开始。
        let ttl = if entry.durable.is_some() {
            self.settings.storage_lease_duration + self.settings.control_deadline
        } else {
            self.settings.result_ttl
        };
        let retention = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .finish(entry.clone(), status, wire.clone(), ttl);
        let Some(retention) = retention else {
            self.metrics.record_ignored(1);
            return false;
        };
        if let Some(lease) = &entry.durable {
            lease.offer(status, wire);
        }
        self.idempotency
            .mark_terminal(entry.id, retention.generation, retention.expires);
        // 持久任务的本机结算只是候选结果，存储 finish 胜出才计终态。
        if entry.durable.is_none() {
            self.record_settled(&entry, status);
        }
        if entry.durable.as_ref().is_some_and(|lease| !lease.is_live()) {
            self.retire_stored(&entry);
        }
        true
    }

    pub fn record_settled(&self, entry: &Entry, status: TaskStatus) {
        let elapsed = Instant::now().saturating_duration_since(entry.admitted_at);
        self.metrics.record_settled(entry.mode, status, elapsed);
    }
}
