use crate::capacity::CapacityLease;
use crate::context::Cancellation;
use crate::registry::ErasedRunner;
use crate::{
    CancelOutcome, CancellationToken, IdempotencyKey, RetryPolicy, TaskId, TaskMode, TaskOrigin,
    TaskStatus,
};
use bytes::Bytes;
use std::any::{Any, TypeId};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tokio::sync::{Notify, OnceCell};
use tokio::time::Instant;

mod result;
pub(crate) use result::ResultSnapshot;

pub(crate) struct WorkItem {
    pub payload: Bytes,
    pub runner: Arc<dyn ErasedRunner>,
    pub origin: TaskOrigin,
    pub deadline: Option<Instant>,
    pub context_deadline: Option<SystemTime>,
    pub retry: RetryPolicy,
    pub idempotency_key: Option<IdempotencyKey>,
    pub result_limit: usize,
    pub attempt: u32,
    pub payload_lease: CapacityLease,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) enum StoredOutcome {
    Succeeded(Bytes),
    FailedBusiness(Bytes),
    FailedMap(Bytes),
    FailedMapNotSealed,
    FailedChildren(crate::MapReport),
    FailedReduce(Bytes),
    RetryExhausted { attempts: u32, last: Bytes },
    FailedPanic,
    FailedCodec,
    FailedResultTooLarge { limit: usize },
    FailedAttemptTimeout { attempt: u32 },
    Cancelled,
    DeadlineExceeded,
    Lost,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct StoredResult {
    pub kind: u16,
    pub version: u32,
    pub outcome: StoredOutcome,
}

pub(crate) struct Entry {
    pub id: TaskId,
    pub kind: u16,
    pub identity: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    pub mode: TaskMode,
    pub origin: TaskOrigin,
    pub cancellation: Arc<Cancellation>,
    pub changed: Notify,
    inflight: Arc<AtomicUsize>,
    idle: Arc<Notify>,
    terminal: AtomicBool,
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
        kind: u16,
        identity: &'static str,
        version: u32,
        type_id: TypeId,
        scheduled: bool,
        work: WorkItem,
        linked_cancellation: Option<CancellationToken>,
        result_lease: CapacityLease,
        inflight: Arc<AtomicUsize>,
        idle: Arc<Notify>,
    ) -> Arc<Self> {
        inflight.fetch_add(1, Ordering::AcqRel);
        let mode = work.runner.mode();
        let origin = work.origin.clone();
        Arc::new(Self {
            id,
            kind,
            identity,
            version,
            type_id,
            mode,
            origin,
            cancellation: Arc::new(Cancellation::new(linked_cancellation)),
            changed: Notify::new(),
            inflight,
            idle,
            terminal: AtomicBool::new(false),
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

    pub fn take_scheduled_work(&self) -> Option<WorkItem> {
        let mut state = self.lock();
        if state.phase != Phase::Scheduled {
            return None;
        }
        state.phase = Phase::Admitting;
        state.work.take()
    }

    pub fn put_promoted_work(&self, work: WorkItem) -> bool {
        let mut state = self.lock();
        if state.phase != Phase::Admitting {
            return false;
        }
        state.phase = Phase::Queued;
        state.status = TaskStatus::Queued;
        state.work = Some(work);
        true
    }

    pub fn take_ready_work(&self) -> Option<WorkItem> {
        let mut state = self.lock();
        if state.phase != Phase::Queued {
            return None;
        }
        let work = state.work.take()?;
        state.phase = Phase::Running;
        state.status = TaskStatus::Running;
        Some(work)
    }

    pub fn begin_mapping(&self) -> bool {
        let mut state = self.lock();
        if state.phase != Phase::Running {
            return false;
        }
        state.status = TaskStatus::Mapping;
        self.changed.notify_waiters();
        true
    }

    pub fn waiting_children(&self) -> bool {
        let mut state = self.lock();
        if state.phase != Phase::Running {
            return false;
        }
        state.status = TaskStatus::WaitingChildren;
        self.changed.notify_waiters();
        true
    }

    pub fn begin_reducing(&self) -> bool {
        let mut state = self.lock();
        if state.phase != Phase::Running {
            return false;
        }
        state.status = TaskStatus::Reducing;
        self.changed.notify_waiters();
        true
    }

    pub fn put_retry(&self, work: WorkItem) -> bool {
        let mut state = self.lock();
        if state.phase != Phase::Running {
            return false;
        }
        state.phase = Phase::RetryWaiting;
        state.status = TaskStatus::Queued;
        state.work = Some(work);
        true
    }

    pub fn retry_ready(&self) -> bool {
        let mut state = self.lock();
        if state.phase != Phase::RetryWaiting {
            return false;
        }
        state.phase = Phase::Queued;
        true
    }

    pub fn finish(
        &self,
        status: TaskStatus,
        wire: Bytes,
        expires: Instant,
        generation: u64,
    ) -> bool {
        let mut state = self.lock();
        if state.phase == Phase::Terminal || !status.is_terminal() {
            return false;
        }
        let Some(mut lease) = state.result_lease.take() else {
            return false;
        };
        if !lease.shrink_bytes_to(wire.len()) {
            state.result_lease = Some(lease);
            return false;
        }
        state.phase = Phase::Terminal;
        state.status = status;
        state.work.take();
        state.result = ResultState::Stored {
            wire,
            expires,
            generation,
            _lease: lease,
            decoded: Arc::new(OnceCell::new()),
        };
        drop(state);
        self.mark_terminal();
        true
    }

    pub fn request_cancel(
        &self,
        wire: Bytes,
        expires: Instant,
        generation: u64,
    ) -> (CancelOutcome, bool) {
        let mut state = self.lock();
        if state.phase == Phase::Terminal {
            return (
                CancelOutcome::TooLate {
                    status: state.status,
                },
                false,
            );
        }
        self.cancellation.cancel();
        if state.phase == Phase::Running {
            return (CancelOutcome::Cancelled, false);
        }
        let Some(mut lease) = state.result_lease.take() else {
            return (CancelOutcome::Cancelled, false);
        };
        if !lease.shrink_bytes_to(wire.len()) {
            state.result_lease = Some(lease);
            return (CancelOutcome::Cancelled, false);
        }
        state.phase = Phase::Terminal;
        state.status = TaskStatus::Cancelled;
        state.work.take();
        state.result = ResultState::Stored {
            wire,
            expires,
            generation,
            _lease: lease,
            decoded: Arc::new(OnceCell::new()),
        };
        drop(state);
        self.mark_terminal();
        (CancelOutcome::Cancelled, true)
    }

    fn mark_terminal(&self) {
        if !self.terminal.swap(true, Ordering::AcqRel) {
            self.inflight.fetch_sub(1, Ordering::AcqRel);
            self.idle.notify_waiters();
            self.changed.notify_waiters();
        }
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
