use crate::{ChildKey, TaskOptionsError};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TriggerError {
    #[error("After trigger must be positive")]
    ZeroDelay,
    #[error("trigger horizon {requested:?} exceeds {limit:?}")]
    Horizon {
        requested: Duration,
        limit: Duration,
    },
    #[error("Cron schedule requires 5, 6, or 7 fields; got {fields}")]
    CronFields { fields: usize },
    #[error("Cron schedule is {bytes} bytes; maximum is {limit}")]
    CronTooLong { bytes: usize, limit: usize },
    #[error("invalid Cron schedule: {0}")]
    CronSyntax(String),
    #[error("Cron schedule has no future occurrence")]
    CronNoFuture,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskSubmitError {
    #[error("Task admission is closed")]
    Closed,
    #[error("EventHandler cannot submit an external root Task")]
    ForbiddenOrigin,
    #[error("Task linked cancellation was already requested")]
    CancelledBeforeAdmission,
    #[error("no Task executor is registered")]
    NoExecutor,
    #[error("Task declaration exceeds its capacity")]
    TooLarge,
    #[error("{0}")]
    InvalidTrigger(TriggerError),
    #[error("{0}")]
    InvalidOptions(TaskOptionsError),
    #[error("Task idempotency key conflicts with an existing admission")]
    IdempotencyConflict,
    #[error("Task admission timed out")]
    AdmissionTimeout,
    #[error("Task payload serialization failed")]
    Serialization,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MapEmitError {
    #[error("duplicate Map child key: {0}")]
    DuplicateKey(ChildKey),
    #[error("Map graph is sealed")]
    Sealed,
    #[error("Map graph was already sealed")]
    AlreadySealed,
    #[error("Map root was cancelled")]
    Cancelled,
    #[error("Map root deadline elapsed")]
    DeadlineExceeded,
    #[error("Map child exceeds graph capacity")]
    Capacity,
    #[error("Map child admission timed out")]
    AdmissionTimeout,
    #[error("Map child serialization failed")]
    Serialization,
    #[error("Map graph is closed")]
    Closed,
}

impl From<TriggerError> for TaskSubmitError {
    fn from(error: TriggerError) -> Self {
        Self::InvalidTrigger(error)
    }
}

impl From<TaskOptionsError> for TaskSubmitError {
    fn from(error: TaskOptionsError) -> Self {
        Self::InvalidOptions(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskStatusError {
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskControlError {
    #[error("Task control operation timed out")]
    Timeout,
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
    #[error("Task control service is closed")]
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ResultReadError {
    #[error("Task result has expired")]
    ResultExpired,
    #[error("Task result could not be decoded")]
    Codec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskLookupError {
    #[error("Task instance was not found")]
    NotFound,
    #[error("Task kind mismatch: expected {expected_kind}, found {actual_kind}")]
    TypeMismatch {
        expected_kind: u16,
        actual_kind: u16,
    },
    #[error("Task schema mismatch: expected {expected_identity}@{expected_version}, found {actual_identity}@{actual_version}")]
    SchemaMismatch {
        expected_identity: &'static str,
        expected_version: u32,
        actual_identity: &'static str,
        actual_version: u32,
    },
}
