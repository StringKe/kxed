use crate::task::{ChildKey, TaskStatus};
use std::fmt::{Display, Formatter};

/// 后台任务进入终态后的完整执行结果。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TaskOutcome<O, E> {
    Succeeded(O),
    Failed(TaskFailure<E>),
    Cancelled,
    DeadlineExceeded,
    Lost,
}

/// Map 子任务的终态记录，供 `MapReduceTask::reduce` 按子任务键顺序消费。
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

/// 任务结算为 `Failed` 时的分类失败原因。
#[non_exhaustive]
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
    /// 结果编不出来，或输入在每次 attempt 都解不成本进程的类型。
    Codec,
    ResultTooLarge {
        limit: usize,
    },
    /// 本机 attempt 期限到期，handler 可能已经产生副作用。
    AttemptTimeout {
        attempt: u32,
    },
    /// 只有按 `RetryPolicy` 可重试的业务错误用尽次数才进入这里；分类为 `Settled` 的错误是 `Business`。
    RetryExhausted {
        attempts: u32,
        last: E,
    },
    /// 本进程没有 execution 资格，集群里也没有可达的 execution 进程。
    NoExecutor,
    MapperStateTooLarge {
        limit: usize,
    },
    /// handler 确定没有运行：亲和目标拒绝、停机或请求未送达。
    NotExecuted {
        attempt: u32,
    },
    /// 请求已经交出但结果未知，handler 可能已经运行。
    Indeterminate {
        attempt: u32,
    },
    /// 记录无法被当前版本解释，多次领取后结算为失败以进入保留期回收。
    Unreadable,
}

impl<E> TaskFailure<E> {
    /// handler 返回的业务错误，不区分是首次失败还是重试用尽。
    pub fn business_error(&self) -> Option<&E> {
        match self {
            Self::Business(error) | Self::Map(error) | Self::Reduce(error) => Some(error),
            Self::RetryExhausted { last, .. } => Some(last),
            _ => None,
        }
    }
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
            Self::NotExecuted { attempt } => {
                write!(formatter, "Task attempt {attempt} did not run")
            }
            Self::Indeterminate { attempt } => {
                write!(formatter, "Task attempt {attempt} outcome is unknown")
            }
            Self::Unreadable => formatter.write_str("Task record cannot be read by this version"),
        }
    }
}

impl<E> std::error::Error for TaskFailure<E> where E: std::error::Error + 'static {}

/// 取消单个任务的操作结局。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelOutcome {
    Cancelled,
    TooLate { status: TaskStatus },
}

/// Map 批次全部子任务终结后的分类统计汇总。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MapReport {
    pub accepted: u32,
    pub succeeded: u32,
    pub failed: u32,
    /// `failed` 中由处理器返回 `Err(E)` 或重试耗尽产生的业务失败数，与 `failed_transport` 之和等于 `failed`。
    pub failed_business: u32,
    /// `failed` 中因单次超时、panic、编解码异常、结果超限、无可用执行节点、未执行或结局未知产生的运行失败数。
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

    pub const fn has_all_succeeded(self) -> bool {
        self.succeeded == self.accepted
    }
}
