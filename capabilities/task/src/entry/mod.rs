use crate::capacity::CapacityLease;
use crate::context::Cancellation;
use crate::registry::ErasedRunner;
use crate::{
    CancellationToken, IdempotencyKey, RetryPolicy, TaskAffinity, TaskId, TaskMode, TaskOrigin,
    TaskStatus,
};
use bytes::Bytes;
use std::any::{Any, TypeId};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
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
    /// 随 `WorkItem` 一起进 retry 队列：一次 attempt 失败后重试必须保持同一个
    /// 亲和判据，退化成无亲和会把重试打到别的进程上。
    pub affinity: Option<TaskAffinity>,
    pub result_limit: usize,
    pub attempt: u32,
    pub durable: Option<Arc<crate::durable::ExecutionLease>>,
    pub retry_due: Option<Instant>,
    pub payload_lease: CapacityLease,
    pub actor: kxed_core::audit::Actor,
    pub trace: crate::runtime::RunTrace,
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
    pub priority: crate::TaskPriority,
    pub queue: Option<&'static str>,
    pub durable: Option<Arc<crate::durable::ExecutionLease>>,
    pub cancellation: Arc<Cancellation>,
    pub changed: Notify,
    inflight: Arc<AtomicUsize>,
    idle: Arc<Notify>,
    terminal: AtomicBool,
    /// 终态由 handler panic 结算；panic 已按 `Panic` 上报，`failed` 结算不再报第二条。
    panicked: AtomicBool,
    state: Mutex<EntryState>,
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
        priority: crate::TaskPriority,
        work: WorkItem,
        linked_cancellation: Option<CancellationToken>,
        result_lease: CapacityLease,
        inflight: Arc<AtomicUsize>,
        idle: Arc<Notify>,
    ) -> Arc<Self> {
        inflight.fetch_add(1, Ordering::AcqRel);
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
            durable,
            cancellation: Arc::new(Cancellation::new(linked_cancellation)),
            changed: Notify::new(),
            inflight,
            idle,
            terminal: AtomicBool::new(false),
            panicked: AtomicBool::new(false),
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
        self.terminal.load(Ordering::Acquire)
    }

    pub fn mark_panicked(&self) {
        self.panicked.store(true, Ordering::Release);
    }

    pub fn has_panicked(&self) -> bool {
        self.panicked.load(Ordering::Acquire)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, EntryState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        if !self.terminal.swap(true, Ordering::AcqRel) {
            self.inflight.fetch_sub(1, Ordering::AcqRel);
            self.idle.notify_waiters();
        }
    }
}
