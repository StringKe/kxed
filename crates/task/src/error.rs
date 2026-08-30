use crate::{ChildKey, TaskOptionsError};
use std::fmt::{Display, Formatter};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TriggerError {
    ZeroDelay,
    Horizon {
        requested: Duration,
        limit: Duration,
    },
    CronFields {
        fields: usize,
    },
    CronTooLong {
        bytes: usize,
        limit: usize,
    },
    CronSyntax(String),
    CronNoFuture,
}

impl Display for TriggerError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroDelay => formatter.write_str("After trigger must be positive"),
            Self::Horizon { requested, limit } => {
                write!(formatter, "trigger horizon {requested:?} exceeds {limit:?}")
            }
            Self::CronFields { fields } => {
                write!(
                    formatter,
                    "Cron schedule requires 5, 6, or 7 fields; got {fields}"
                )
            }
            Self::CronTooLong { bytes, limit } => {
                write!(
                    formatter,
                    "Cron schedule is {bytes} bytes; maximum is {limit}"
                )
            }
            Self::CronSyntax(reason) => write!(formatter, "invalid Cron schedule: {reason}"),
            Self::CronNoFuture => formatter.write_str("Cron schedule has no future occurrence"),
        }
    }
}

impl std::error::Error for TriggerError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskSubmitError {
    Closed,
    ForbiddenOrigin,
    CancelledBeforeAdmission,
    NoExecutor,
    TooLarge,
    InvalidTrigger(TriggerError),
    InvalidOptions(TaskOptionsError),
    IdempotencyConflict,
    AdmissionTimeout,
    Serialization,
}

impl Display for TaskSubmitError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => formatter.write_str("Task admission is closed"),
            Self::ForbiddenOrigin => {
                formatter.write_str("EventHandler cannot submit an external root Task")
            }
            Self::CancelledBeforeAdmission => {
                formatter.write_str("Task linked cancellation was already requested")
            }
            Self::NoExecutor => formatter.write_str("no Task executor is registered"),
            Self::TooLarge => formatter.write_str("Task declaration exceeds its capacity"),
            Self::InvalidTrigger(error) => Display::fmt(error, formatter),
            Self::InvalidOptions(error) => Display::fmt(error, formatter),
            Self::IdempotencyConflict => {
                formatter.write_str("Task idempotency key conflicts with an existing admission")
            }
            Self::AdmissionTimeout => formatter.write_str("Task admission timed out"),
            Self::Serialization => formatter.write_str("Task payload serialization failed"),
        }
    }
}

impl std::error::Error for TaskSubmitError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapEmitError {
    DuplicateKey(ChildKey),
    Sealed,
    AlreadySealed,
    Cancelled,
    DeadlineExceeded,
    Capacity,
    AdmissionTimeout,
    Serialization,
    Closed,
}

impl Display for MapEmitError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateKey(key) => write!(formatter, "duplicate Map child key: {key}"),
            Self::Sealed => formatter.write_str("Map graph is sealed"),
            Self::AlreadySealed => formatter.write_str("Map graph was already sealed"),
            Self::Cancelled => formatter.write_str("Map root was cancelled"),
            Self::DeadlineExceeded => formatter.write_str("Map root deadline elapsed"),
            Self::Capacity => formatter.write_str("Map child exceeds graph capacity"),
            Self::AdmissionTimeout => formatter.write_str("Map child admission timed out"),
            Self::Serialization => formatter.write_str("Map child serialization failed"),
            Self::Closed => formatter.write_str("Map graph is closed"),
        }
    }
}

impl std::error::Error for MapEmitError {}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatusError {
    OwnerUnavailable,
}

impl Display for TaskStatusError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Task owner is unavailable")
    }
}

impl std::error::Error for TaskStatusError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskControlError {
    Timeout,
    OwnerUnavailable,
    Closed,
}

impl Display for TaskControlError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Timeout => "Task control operation timed out",
            Self::OwnerUnavailable => "Task owner is unavailable",
            Self::Closed => "Task control service is closed",
        })
    }
}

impl std::error::Error for TaskControlError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultReadError {
    ResultExpired,
    Codec,
}

impl Display for ResultReadError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::ResultExpired => "Task result has expired",
            Self::Codec => "Task result could not be decoded",
        })
    }
}

impl std::error::Error for ResultReadError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskLookupError {
    NotFound,
    TypeMismatch {
        expected_kind: u16,
        actual_kind: u16,
    },
    SchemaMismatch {
        expected_identity: &'static str,
        expected_version: u32,
        actual_identity: &'static str,
        actual_version: u32,
    },
}

impl Display for TaskLookupError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("Task instance was not found"),
            Self::TypeMismatch {
                expected_kind,
                actual_kind,
            } => write!(
                formatter,
                "Task kind mismatch: expected {expected_kind}, found {actual_kind}"
            ),
            Self::SchemaMismatch {
                expected_identity,
                expected_version,
                actual_identity,
                actual_version,
            } => write!(
                formatter,
                "Task schema mismatch: expected {expected_identity}@{expected_version}, found {actual_identity}@{actual_version}"
            ),
        }
    }
}

impl std::error::Error for TaskLookupError {}
