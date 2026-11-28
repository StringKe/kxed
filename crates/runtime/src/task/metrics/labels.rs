use super::{
    AttemptOutcome, CronOccurrenceOutcome, RemoteExecuteOutcome, ResultReadOutcome,
    SeenTransferOutcome,
};
use crate::task::storage::TaskStoreError;
use crate::task::{TaskMode, TaskOrigin, TaskStatus, TaskSubmitError};

pub(super) const MODES: [&str; 3] = ["normal", "map", "map_reduce"];
pub(super) const TRIGGERS: [&str; 4] = ["now", "at", "after", "cron"];
pub(super) const TERMINALS: [&str; 6] = [
    "succeeded",
    "failed",
    "cancelled",
    "deadline_exceeded",
    "lost",
    "dead",
];
pub(super) const REJECT_REASONS: [&str; 14] = [
    "closed",
    "forbidden",
    "cancelled",
    "no_executor",
    "too_large",
    "invalid_trigger",
    "invalid_options",
    "idempotency",
    "timeout",
    "serialization",
    "storage",
    "overload",
    "results_full",
    "transaction",
];
pub(super) const ATTEMPTS: [&str; 8] = [
    "success",
    "business",
    "panic",
    "codec",
    "timeout",
    "lost",
    "not_executed",
    "indeterminate",
];
pub(super) const SETTLEMENT_IGNORES: [&str; 3] = ["stale", "duplicate", "generation"];
pub(super) const ROUTES: [&str; 2] = ["local", "remote"];
pub(super) const CANCELS: [&str; 2] = ["cancelled", "too_late"];
pub(super) const READS: [&str; 4] = ["ok", "expired", "mismatch", "not_found"];
pub(super) const OCCURRENCES: [&str; 4] = ["accepted", "skipped", "cancelled", "deferred"];
pub(super) const SEEN_TRANSFERS: [&str; 4] = ["applied", "stale", "unknown", "failed"];
pub(super) const HANDOFFS: [&str; 2] = ["released", "exhausted"];
pub(super) const REMOTE_OUTCOMES: [&str; 6] = [
    "executed",
    "fallback",
    "indeterminate",
    "panic",
    "no_executor",
    "affinity_unavailable",
];

pub(super) fn start_index(mode: TaskMode, origin: &TaskOrigin) -> usize {
    mode_index(mode) * TRIGGERS.len() + origin_index(origin)
}

pub(super) fn status_index(status: TaskStatus) -> Option<usize> {
    Some(match status {
        TaskStatus::Succeeded => 0,
        TaskStatus::Failed => 1,
        TaskStatus::Cancelled => 2,
        TaskStatus::DeadlineExceeded => 3,
        TaskStatus::Lost => 4,
        TaskStatus::Dead => 5,
        _ => return None,
    })
}

pub(super) fn terminal_index(mode: TaskMode, status: TaskStatus) -> Option<usize> {
    Some(mode_index(mode) * TERMINALS.len() + status_index(status)?)
}

pub(super) fn reject_index(error: &TaskSubmitError) -> usize {
    match error {
        TaskSubmitError::Closed => 0,
        TaskSubmitError::ForbiddenOrigin => 1,
        TaskSubmitError::CancelledBeforeAdmission => 2,
        TaskSubmitError::NoExecutor => 3,
        TaskSubmitError::TooLarge => 4,
        TaskSubmitError::InvalidTrigger(_) => 5,
        TaskSubmitError::InvalidOptions(_) => 6,
        TaskSubmitError::IdempotencyConflict => 7,
        TaskSubmitError::AdmissionTimeout => 8,
        TaskSubmitError::Serialization => 9,
        TaskSubmitError::Storage(TaskStoreError::Overloaded) => 11,
        TaskSubmitError::Storage(_) => 10,
        TaskSubmitError::ResultsFull => 12,
        TaskSubmitError::TransactionUnsupported => 13,
    }
}

pub(super) fn occurrence_index(outcome: CronOccurrenceOutcome) -> usize {
    match outcome {
        CronOccurrenceOutcome::Accepted => 0,
        CronOccurrenceOutcome::Skipped => 1,
        CronOccurrenceOutcome::Cancelled => 2,
        CronOccurrenceOutcome::Deferred => 3,
    }
}

pub(super) fn attempt_index(outcome: AttemptOutcome) -> usize {
    match outcome {
        AttemptOutcome::Success => 0,
        AttemptOutcome::Business => 1,
        AttemptOutcome::Panic => 2,
        AttemptOutcome::Codec => 3,
        AttemptOutcome::Timeout => 4,
        AttemptOutcome::Lost => 5,
        AttemptOutcome::NotExecuted => 6,
        AttemptOutcome::Indeterminate => 7,
    }
}

pub(super) fn read_index(outcome: ResultReadOutcome) -> usize {
    match outcome {
        ResultReadOutcome::Ok => 0,
        ResultReadOutcome::Expired => 1,
        ResultReadOutcome::Mismatch => 2,
        ResultReadOutcome::NotFound => 3,
    }
}

pub(super) fn remote_execute_index(outcome: RemoteExecuteOutcome) -> usize {
    match outcome {
        RemoteExecuteOutcome::Executed => 0,
        RemoteExecuteOutcome::Fallback => 1,
        RemoteExecuteOutcome::Indeterminate => 2,
        RemoteExecuteOutcome::Panic => 3,
        RemoteExecuteOutcome::NoExecutor => 4,
        RemoteExecuteOutcome::AffinityUnavailable => 5,
    }
}

pub(super) fn seen_transfer_index(outcome: SeenTransferOutcome) -> usize {
    match outcome {
        SeenTransferOutcome::Applied => 0,
        SeenTransferOutcome::Stale => 1,
        SeenTransferOutcome::Unknown => 2,
        SeenTransferOutcome::Failed => 3,
    }
}

pub(super) fn mode_index(mode: TaskMode) -> usize {
    match mode {
        TaskMode::Normal => 0,
        TaskMode::Map => 1,
        TaskMode::MapReduce => 2,
    }
}

fn origin_index(origin: &TaskOrigin) -> usize {
    match origin {
        // failed 钩子在父记录结算时立即接纳，按立即提交计，不另开 trigger 标签。
        TaskOrigin::Instance(crate::task::InstanceTrigger::Now) | TaskOrigin::Failed(_) => 0,
        TaskOrigin::Instance(crate::task::InstanceTrigger::At(_)) => 1,
        TaskOrigin::Instance(crate::task::InstanceTrigger::After(_)) => 2,
        TaskOrigin::Cron(_) => 3,
    }
}
