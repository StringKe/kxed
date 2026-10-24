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
use tokio::sync::{Notify, Semaphore};
use tokio::time::Instant;

mod admission;
mod cleanup;
mod cron;
mod deadline;
mod engine;
mod execution;
mod graph;
mod inflight;
mod janitor;
mod metrics;
mod queue_slots;
mod queues;
mod scheduler;
mod shared_pools;
mod trace;
pub(crate) use admission::{admit_encoded_root, EncodedRoot};
pub(crate) use cron::{
    admit_occurrence, announce_new_schedule, announce_owned_templates, deliver_handoff,
    initial_occurrence, send_handoff, CronAdmissionDone, CronAdmitReply, CronAdmitRequest,
    CronLabel, CronRecord, NewCronRecord, SeenHandoffReply, SeenHandoffRequest, SEEN_LIMIT,
};
pub(crate) use deadline::{deadline_after, run_before_deadline, RESULT_POLL_LIMIT};
pub(crate) use execution::ForwardedAttempts;
use execution::RemoteTasks;
pub(crate) use inflight::{InflightGuard, RemoteAdmission};
use janitor::Janitor;
pub(crate) use queue_slots::{QueueSlot, QueueSlots};
use queues::{ReadyQueue, RetryQueue, ScheduledQueue};
pub(crate) use scheduler::run_scheduler;
pub(crate) use trace::RunTrace;

pub(crate) enum Execution {
    Success(Bytes),
    Business(Bytes),
    Reduce(Bytes),
    ResultTooLarge,
    /// 结果或业务错误编不出来：handler 已运行，结局已定。
    Codec,
    /// 输入解不成本进程的类型：handler 没运行，换一个进程可能解得开。
    InputUnreadable,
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
    /// 与 `activation` 一样在激活前写入一次，之后每次 Normal Task attempt 都经过它。
    pub middleware: OnceLock<crate::middleware::Chain>,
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
    #[cfg(test)]
    pub supervisor_probe: crate::service::SupervisorProbe,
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
    /// 远端执行面的并发上限，默认与 `concurrency` 同源，否则入站执行只受 fabric 的 ask 槽约束。
    pub remote_running: Arc<Semaphore>,
    /// 入站 Result long poll 的并发上限，远低于 fabric 的 session ask 槽。
    pub result_polls: Arc<Semaphore>,
    local_running: Arc<Semaphore>,
    /// 配置了并发的队列各自的执行名额，本机执行与入站远端执行共用。
    pub queue_slots: QueueSlots,
    pub remote_tasks: RemoteTasks,
    pub forwarded: Arc<ForwardedAttempts>,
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
        let remote_concurrency = settings.remote_concurrency.unwrap_or(settings.concurrency);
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
                settings.map_child_items,
                settings.map_child_payload_bytes,
            ),
            graph_child_result_pool: CapacityPool::new(
                settings.map_child_result_items,
                settings.map_child_result_bytes,
            ),
            graph_bytes_pool: BytePool::new(settings.map_total_bytes),
            local_running: Arc::new(Semaphore::new(settings.concurrency)),
            queue_slots: QueueSlots::new(&settings.queues),
            settings,
            notify: Notify::new(),
            idle: Arc::new(Notify::new()),
            inflight: Arc::new(AtomicUsize::new(0)),
            activation: OnceLock::new(),
            middleware: OnceLock::new(),
            external_open: AtomicBool::new(true),
            draining: AtomicBool::new(false),
            drain_started: tokio_util::sync::CancellationToken::new(),
            shutdown_requested: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            lease_stop: tokio_util::sync::CancellationToken::new(),
            owner_failed: AtomicBool::new(false),
            done: AtomicBool::new(false),
            done_notify: Notify::new(),
            #[cfg(test)]
            supervisor_probe: Default::default(),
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
            forwarded: Arc::default(),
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

    pub fn get(&self, id: TaskId) -> Option<Arc<Entry>> {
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
                self.record_terminal(entry, TaskStatus::Cancelled);
            }
        }
        self.remove_waiting(entry.id);
        self.notify.notify_one();
        outcome
    }

    pub fn finish(&self, entry: Arc<Entry>, status: TaskStatus, outcome: StoredOutcome) -> bool {
        self.clear_promoting(entry.id);
        let panicked = matches!(outcome, StoredOutcome::FailedPanic);
        let Some((status, wire)) = ResultLedger::prepare(&entry, status, outcome) else {
            self.metrics.record_settlement_ignore(0);
            return false;
        };
        // 持久结果在提交确认前占用本机容量，数据库 retention 从提交时开始。
        let ttl = if entry.durable.is_some() {
            self.settings.storage_lease_duration + self.settings.control_timeout()
        } else {
            self.settings.result_ttl
        };
        let retention = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .finish(entry.clone(), status, wire.clone(), ttl);
        let Some(retention) = retention else {
            self.metrics.record_settlement_ignore(1);
            return false;
        };
        if panicked {
            entry.mark_panicked();
        }
        if let Some(lease) = &entry.durable {
            lease.offer(status, wire);
        }
        self.idempotency
            .mark_terminal(entry.id, retention.generation, retention.expires);
        // 持久任务的本机结算只是候选结果，存储 finish 胜出才计终态。
        if entry.durable.is_none() {
            self.record_terminal(&entry, status);
        }
        if entry.durable.as_ref().is_some_and(|lease| !lease.is_live()) {
            self.retire_stored(&entry);
        }
        true
    }

    pub fn record_terminal(&self, entry: &Entry, status: TaskStatus) {
        let elapsed = Instant::now().saturating_duration_since(entry.admitted_at);
        self.metrics
            .record_terminal(entry.name, entry.mode, status, elapsed);
        crate::durable::report_settled(entry.name, status, entry.has_panicked());
    }
}
