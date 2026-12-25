use crate::task::capacity::{BytePool, CapacityPool};
use crate::task::cron::CronScheduleId;
use crate::task::entry::Entry;
use crate::task::graph::GraphRoot;
use crate::task::idempotency::IdempotencyLedger;
use crate::task::metrics::TaskMetrics;
use crate::task::result_store::ResultLedger;
use crate::task::runtime::cron::CronRuntime;
use crate::task::{CronPlacement, TaskId, TaskRouteAdapter, TaskSettings, TaskSubmitError};
use bytes::Bytes;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicBool;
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
mod settlement;
mod shared_pools;
mod trace;
pub(crate) use admission::{EncodedRoot, admit_encoded_root};
pub(crate) use cron::{
    CronAdmissionDone, CronAdmitReply, CronAdmitRequest, CronLabel, CronRecord, NewCronRecord,
    SEEN_LIMIT, SeenHandoffReply, SeenHandoffRequest, admit_occurrence, announce_new_schedule,
    announce_owned_templates, deliver_handoff, initial_occurrence, send_handoff,
};
pub(crate) use deadline::{RESULT_POLL_LIMIT, deadline_after, run_before_deadline};
pub(crate) use execution::ForwardedAttempts;
use execution::RemoteTasks;
pub(crate) use inflight::{Inflight, InflightGuard, RemoteAdmission};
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
    /// 结果或业务错误序列化失败：处理器已运行，终态已定。
    Codec,
    /// 输入无法按本进程类型解码：处理器未运行，可转交其他进程重试。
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
    pub inflight: crate::task::sync::Arc<Inflight>,
    /// 绑定插件图后跟随全图激活状态开放业务准入；独立构造的 `TaskService` 视为已激活。
    pub activation: OnceLock<kxed_core::plugin::PluginActivation>,
    /// 激活前一次性写入，包裹每次 NormalTask 执行尝试。
    pub middleware: OnceLock<crate::task::middleware::Chain>,
    pub external_open: AtomicBool,
    pub draining: AtomicBool,
    /// 排空或停机启动时触发取消，通知领取通道终止未决后台拉取。
    pub drain_started: tokio_util::sync::CancellationToken,
    /// 任务预排空与停机协作信号：与业务 `TaskHandle::cancel()` 解耦，供运行中的长任务感知并主动交还。
    /// 使用可替换令牌支持管理端口解除预排空（`DELETE /drain/tasks` / `POST /drain/tasks/resume`）。
    drain_token: RwLock<crate::task::CancellationToken>,
    /// 标识 `shutdown_for` 发起的正常停机；非预期退出时由退出守卫将未结算任务标为 `Lost`。
    pub shutdown_requested: AtomicBool,
    pub stopping: AtomicBool,
    /// 与 `stopping` 同步取消，作为持久租约父令牌驱动等待中的执行立即进入释放流程。
    pub lease_stop: tokio_util::sync::CancellationToken,
    pub owner_failed: AtomicBool,
    pub done: AtomicBool,
    pub done_notify: Notify,
    #[cfg(test)]
    pub supervisor_probe: crate::task::service::SupervisorProbe,
    pub janitor: Janitor,
    pub admission: RwLock<()>,
    ready: Mutex<ReadyQueue>,
    scheduled: Mutex<ScheduledQueue>,
    retry: Mutex<RetryQueue>,
    running: Mutex<HashMap<TaskId, Arc<Entry>>>,
    /// 暂存已弹出延时队列、正等待推入就绪队列的条目，确保调度器异常退出时退出守卫仍能结算它。
    promoting: Mutex<Option<Arc<Entry>>>,
    linked: Mutex<Vec<Arc<Entry>>>,
    entries: Mutex<HashMap<TaskId, Weak<Entry>>>,
    ledger: Mutex<ResultLedger>,
    graphs: Mutex<HashMap<TaskId, Arc<GraphRoot>>>,
    graph_order: Mutex<VecDeque<TaskId>>,
    pub adapter: Arc<dyn TaskRouteAdapter>,
    pub metrics: Arc<TaskMetrics>,
    /// 入站远端执行的并发信号量，缺省等于 `concurrency`。
    pub remote_running: Arc<Semaphore>,
    /// 入站结果长轮询的并发上限。
    pub result_polls: Arc<Semaphore>,
    local_running: Arc<Semaphore>,
    /// 按队列配置的并发许可池，由本机与入站远端执行共享。
    pub queue_slots: QueueSlots,
    pub remote_tasks: RemoteTasks,
    pub forwarded: Arc<ForwardedAttempts>,
    /// `drain_for` 记录的排空截止时刻，用于区分窗口内可运行的定时项与需就地取消的定时项。
    drain_deadline: Mutex<Option<Instant>>,
    /// 声明式 Cron 绑定的心跳 slug：对应计划触发的任务成功终态时写结构化 `heartbeat` 日志。
    cron_heartbeats: RwLock<HashMap<CronScheduleId, String>>,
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
            inflight: Inflight::new(),
            activation: OnceLock::new(),
            middleware: OnceLock::new(),
            external_open: AtomicBool::new(true),
            draining: AtomicBool::new(false),
            drain_started: tokio_util::sync::CancellationToken::new(),
            drain_token: RwLock::new(crate::task::CancellationToken::new()),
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
            cron_heartbeats: RwLock::new(HashMap::new()),
        })
    }

    /// 判断运行时是否已完成激活；未绑定插件图的独立 `TaskService` 直接视为已激活。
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

    /// 读取当前生效的任务预排空令牌；新启动的任务拿到解除预排空后的新令牌。
    pub(crate) fn current_drain_token(&self) -> crate::task::CancellationToken {
        self.drain_token
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// 触发任务预排空：停止本实例继续领取新任务与新 Cron 触发，并唤醒运行中任务的 `drain_token`。
    pub(crate) fn begin_task_drain(&self) {
        self.drain_token
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .cancel();
        self.notify.notify_one();
    }

    /// 解除通过管理端口发起的任务预排空，恢复领取新任务与 Cron 触发。
    /// 若实例已进入不可逆的停机阶段（`draining` / `stopping` / `shutdown_requested`），拒绝恢复并返回 `false`。
    pub(crate) fn resume_task_drain(&self) -> bool {
        if self.draining.load(std::sync::atomic::Ordering::Acquire)
            || self.stopping.load(std::sync::atomic::Ordering::Acquire)
            || self
                .shutdown_requested
                .load(std::sync::atomic::Ordering::Acquire)
        {
            return false;
        }
        let mut token = self
            .drain_token
            .write()
            .unwrap_or_else(|error| error.into_inner());
        if token.is_cancelled() {
            *token = crate::task::CancellationToken::new();
        }
        drop(token);
        self.notify.notify_one();
        true
    }

    pub(crate) fn register_cron_heartbeat(&self, id: CronScheduleId, slug: &str) {
        let slug = slug.trim();
        let mut guard = self
            .cron_heartbeats
            .write()
            .unwrap_or_else(|error| error.into_inner());
        if slug.is_empty() {
            guard.remove(&id);
        } else {
            guard.insert(id, slug.to_owned());
        }
    }

    pub(crate) fn cron_heartbeat(&self, id: CronScheduleId) -> Option<String> {
        self.cron_heartbeats
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .get(&id)
            .cloned()
    }

    pub(crate) fn is_task_draining(&self) -> bool {
        self.draining.load(std::sync::atomic::Ordering::Acquire)
            || self.current_drain_token().is_cancelled()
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
}
