use crate::{ChildKey, TaskStatus};
use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TaskOutcome<O, E> {
    Succeeded(O),
    Failed(TaskFailure<E>),
    Cancelled,
    DeadlineExceeded,
    Lost,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MapChildOutcome<O, E> {
    pub child_key: ChildKey,
    pub attempts: u32,
    pub outcome: std::sync::Arc<TaskOutcome<O, E>>,
}

impl<O, E> TaskOutcome<O, E> {
    pub const fn status(&self) -> TaskStatus {
        match self {
            Self::Succeeded(_) => TaskStatus::Succeeded,
            Self::Failed(_) => TaskStatus::Failed,
            Self::Cancelled => TaskStatus::Cancelled,
            Self::DeadlineExceeded => TaskStatus::DeadlineExceeded,
            Self::Lost => TaskStatus::Lost,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TaskFailure<E> {
    Business(E),
    Map(E),
    MapNotSealed,
    ChildFailed { key: ChildKey },
    Children { report: MapReport },
    Reduce(E),
    Panic,
    Codec,
    ResultTooLarge { limit: usize },
    AttemptTimeout { attempt: u32 },
    RetryExhausted { attempts: u32, last: E },
}

impl<E: Display> Display for TaskFailure<E> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Business(error) => write!(formatter, "Task failed: {error}"),
            Self::Map(error) => write!(formatter, "Task map stage failed: {error}"),
            Self::MapNotSealed => formatter.write_str("Task mapper returned without sealing"),
            Self::ChildFailed { key } => write!(formatter, "Task child {key} failed"),
            Self::Children { report } => write!(
                formatter,
                "Task children failed: {} of {} accepted children succeeded",
                report.succeeded, report.accepted
            ),
            Self::Reduce(error) => write!(formatter, "Task reduce stage failed: {error}"),
            Self::Panic => formatter.write_str("Task panicked"),
            Self::Codec => formatter.write_str("Task codec failed"),
            Self::ResultTooLarge { limit } => {
                write!(
                    formatter,
                    "Task result exceeds its {limit}-byte declaration"
                )
            }
            Self::AttemptTimeout { attempt } => {
                write!(formatter, "Task attempt {attempt} timed out")
            }
            Self::RetryExhausted { attempts, last } => {
                write!(formatter, "Task exhausted {attempts} attempts: {last}")
            }
        }
    }
}

impl<E> std::error::Error for TaskFailure<E> where E: std::error::Error + 'static {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelOutcome {
    Cancelled,
    TooLate { status: TaskStatus },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MapReport {
    pub accepted: u32,
    pub succeeded: u32,
    pub failed: u32,
    pub cancelled: u32,
    pub deadline_exceeded: u32,
    pub lost: u32,
    pub attempts: u32,
}

impl MapReport {
    pub fn checked(
        succeeded: u32,
        failed: u32,
        cancelled: u32,
        deadline_exceeded: u32,
        lost: u32,
        attempts: u32,
    ) -> Option<Self> {
        let accepted = succeeded
            .checked_add(failed)?
            .checked_add(cancelled)?
            .checked_add(deadline_exceeded)?
            .checked_add(lost)?;
        Some(Self {
            accepted,
            succeeded,
            failed,
            cancelled,
            deadline_exceeded,
            lost,
            attempts,
        })
    }

    pub const fn all_succeeded(self) -> bool {
        self.succeeded == self.accepted
    }
}
