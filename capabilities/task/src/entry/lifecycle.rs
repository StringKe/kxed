use super::{Entry, Phase, ResultState, WorkItem};
use crate::{CancelOutcome, TaskStatus};
use bytes::Bytes;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::sync::OnceCell;
use tokio::time::Instant;

/// `Entry` 的阶段迁移与终态落盘方法：与构造、只读查询分开维护，便于单独审视状态机边界。
impl Entry {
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

    pub fn begin_waiting_children(&self) -> bool {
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

    pub fn queue_retry(&self) -> bool {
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
            if state.status == TaskStatus::Cancelled {
                return (CancelOutcome::Cancelled, false);
            }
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

    pub(super) fn mark_terminal(&self) {
        if !self.terminal.swap(true, Ordering::AcqRel) {
            self.inflight.fetch_sub(1, Ordering::AcqRel);
            self.idle.notify_waiters();
            self.changed.notify_waiters();
        }
    }
}
