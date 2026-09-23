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
    ChildFailed {
        key: ChildKey,
    },
    Children {
        report: MapReport,
    },
    Reduce(E),
    Panic,
    Codec,
    ResultTooLarge {
        limit: usize,
    },
    AttemptTimeout {
        attempt: u32,
    },
    RetryExhausted {
        attempts: u32,
        last: E,
    },
    /// 本进程没有 execution 资格，集群里也没有可达的 execution 进程。
    NoExecutor,
    MapperStateTooLarge {
        limit: usize,
    },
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
            Self::NoExecutor => formatter.write_str("Task has no execution process"),
            Self::MapperStateTooLarge { limit } => {
                write!(
                    formatter,
                    "Task mapper state exceeds its {limit}-byte input declaration"
                )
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
    /// `failed` 中 handler 自己返回 `Err(E)` 或重试耗尽的部分。与
    /// `failed_transport` 相加恒等于 `failed`，只用于区分业务拒绝与执行侧故障。
    pub failed_business: u32,
    /// `failed` 中 attempt 超时、panic、编解码失败、结果超限与无可用 executor 的部分。
    pub failed_transport: u32,
    pub cancelled: u32,
    pub deadline_exceeded: u32,
    pub lost: u32,
    pub attempts: u32,
}

impl MapReport {
    pub fn checked(
        succeeded: u32,
        failed_business: u32,
        failed_transport: u32,
        cancelled: u32,
        deadline_exceeded: u32,
        lost: u32,
        attempts: u32,
    ) -> Option<Self> {
        let failed = failed_business.checked_add(failed_transport)?;
        let accepted = succeeded
            .checked_add(failed)?
            .checked_add(cancelled)?
            .checked_add(deadline_exceeded)?
            .checked_add(lost)?;
        Some(Self {
            accepted,
            succeeded,
            failed,
            failed_business,
            failed_transport,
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
