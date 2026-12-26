use crate::task::capacity::CapacityLease;
use crate::task::context::Cancellation;
use crate::task::registry::ErasedRunner;
use crate::task::runtime::Inflight;
use crate::task::sync::atomic::{AtomicBool, Ordering};
use crate::task::sync::{Arc as SyncArc, Mutex, MutexGuard};
use crate::task::{
    CancellationToken, IdempotencyKey, RetryPolicy, TaskAffinity, TaskId, TaskMode, TaskOrigin,
    TaskStatus,
};
use bytes::Bytes;
use std::any::{Any, TypeId};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::{Notify, OnceCell};
use tokio::time::Instant;

mod lifecycle;
mod outcome;
mod result;
pub(crate) use outcome::{StoredOutcome, StoredResult};
pub(crate) use result::ResultSnapshot;

pub(crate) struct WorkItem {
    pub payload: Bytes,
    pub runner: Arc<dyn ErasedRunner>,
    pub origin: TaskOrigin,
    pub deadline: Option<Instant>,
    pub context_deadline: Option<SystemTime>,
    pub retry: RetryPolicy,
    pub idempotency_key: Option<IdempotencyKey>,
    /// 随 `WorkItem` 进入重试队列，确保后续重试沿用同一亲和路由。
    pub affinity: Option<TaskAffinity>,
    pub result_limit: usize,
    pub attempt: u32,
    pub durable: Option<Arc<crate::task::durable::ExecutionLease>>,
    pub retry_due: Option<Instant>,
    pub payload_lease: CapacityLease,
    pub actor: kxed_core::audit::Actor,
    pub trace: crate::task::runtime::RunTrace,
    /// 显式内存模式下 `TaskCtx::checkpoint` 写下的进度，随重试带到下一次 attempt；持久模式存在信封里。
    pub progress: Option<Bytes>,
}

pub(crate) struct Entry {
    pub id: TaskId,
    /// 接纳时刻，终态时写入 `kxed_task_duration_seconds` 直方图。
    pub admitted_at: Instant,
    pub kind: u64,
    pub name: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    pub mode: TaskMode,
    pub origin: TaskOrigin,
    pub priority: crate::task::TaskPriority,
    pub queue: Option<&'static str>,
    /// `WorkItem` 在终态前已被取走，失败日志仍要用它解出业务错误的文本。
    pub runner: Arc<dyn ErasedRunner>,
    pub durable: Option<Arc<crate::task::durable::ExecutionLease>>,
    pub cancellation: Arc<Cancellation>,
    pub changed: Notify,
    idle: Arc<Notify>,
    terminal: Terminal,
    /// 标记终态由处理器 panic 触发，避免 `failed` 结算路径重复上报异常。
    panicked: AtomicBool,
    /// 当前 attempt 是否通过 `TaskCtx::suppress_heartbeat()` 主动抑制本次 Cron 心跳日志。
    heartbeat_suppressed: Arc<std::sync::atomic::AtomicBool>,
    state: Mutex<EntryState>,
}

/// 终结路径的去重：`mark_terminal` 与 `Drop` 竞争时只有一方归还 inflight 名额。
pub(crate) struct Terminal {
    flag: AtomicBool,
    inflight: SyncArc<Inflight>,
}

impl Terminal {
    pub fn new(inflight: SyncArc<Inflight>) -> Self {
        Self {
            flag: AtomicBool::new(false),
            inflight,
        }
    }

    pub fn is_terminal(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    /// 首次终结返回 true；调用方负责通知等待者。
    pub fn begin_terminal(&self) -> bool {
        if self.flag.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.inflight.remove();
        true
    }
}

struct EntryState {
    status: TaskStatus,
    phase: Phase,
    work: Option<WorkItem>,
    result_lease: Option<CapacityLease>,
    result: ResultState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Scheduled,
    Admitting,
    Queued,
    Running,
    RetryWaiting,
    Terminal,
}

enum ResultState {
    Pending,
    Stored {
        wire: Bytes,
        expires: Instant,
        generation: u64,
        _lease: CapacityLease,
        decoded: Arc<OnceCell<Arc<dyn Any + Send + Sync>>>,
    },
    Expired,
}

impl Entry {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: TaskId,
        kind: u64,
        name: &'static str,
        version: u32,
        type_id: TypeId,
        scheduled: bool,
        priority: crate::task::TaskPriority,
        work: WorkItem,
        linked_cancellation: Option<CancellationToken>,
        result_lease: CapacityLease,
        inflight: SyncArc<Inflight>,
        idle: Arc<Notify>,
    ) -> Arc<Self> {
        inflight.add();
        let mode = work.runner.mode();
        let queue = work.runner.queue();
        let origin = work.origin.clone();
        let durable = work.durable.clone();
        Arc::new(Self {
            id,
            admitted_at: Instant::now(),
            kind,
            name,
            version,
            type_id,
            mode,
            origin,
            priority,
            queue,
            runner: work.runner.clone(),
            durable,
            cancellation: Arc::new(Cancellation::new(linked_cancellation)),
            changed: Notify::new(),
            terminal: Terminal::new(inflight),
            idle,
            panicked: AtomicBool::new(false),
            heartbeat_suppressed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            state: Mutex::new(EntryState {
                status: if scheduled {
                    TaskStatus::Scheduled
                } else {
                    TaskStatus::Queued
                },
                phase: if scheduled {
                    Phase::Scheduled
                } else {
                    Phase::Queued
                },
                work: Some(work),
                result_lease: Some(result_lease),
                result: ResultState::Pending,
            }),
        })
    }

    pub fn status(&self) -> TaskStatus {
        self.lock().status
    }

    pub fn queued_deadline(&self) -> Option<Instant> {
        let state = self.lock();
        (state.phase == Phase::Queued)
            .then(|| state.work.as_ref().and_then(|work| work.deadline))
            .flatten()
    }

    pub fn linked_cancellation(&self) -> Option<CancellationToken> {
        self.cancellation.linked()
    }

    pub fn is_terminal(&self) -> bool {
        self.terminal.is_terminal()
    }

    pub fn mark_panicked(&self) {
        self.panicked.store(true, Ordering::Release);
    }

    pub fn has_panicked(&self) -> bool {
        self.panicked.load(Ordering::Acquire)
    }

    pub fn heartbeat_suppressed_flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        Arc::clone(&self.heartbeat_suppressed)
    }

    pub fn reset_heartbeat_suppression(&self) {
        self.heartbeat_suppressed
            .store(false, std::sync::atomic::Ordering::Release);
    }

    pub fn is_heartbeat_suppressed(&self) -> bool {
        self.heartbeat_suppressed
            .load(std::sync::atomic::Ordering::Acquire)
    }

    fn lock(&self) -> MutexGuard<'_, EntryState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        if self.terminal.begin_terminal() {
            self.idle.notify_waiters();
        }
    }
}
