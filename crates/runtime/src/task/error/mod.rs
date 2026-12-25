use crate::task::{ChildKey, TaskOptionsError};
use std::time::Duration;

mod class;
#[cfg(test)]
mod class_tests;
mod failure;
mod http;
#[cfg(test)]
mod http_tests;
mod input;
#[cfg(test)]
mod input_tests;
mod store;
#[cfg(test)]
mod tests;

/// 延时触发器与 Cron 表达式解析校验错误。
#[non_exhaustive]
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
    #[error(
        "Cron misfire and overlap policies require Task storage; explicit in-memory mode accepts only the defaults CronMisfire::Latest and CronOverlap::Allow"
    )]
    CronPolicyNeedsStorage,
}

/// 任务提交准入阶段的错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskSubmitError {
    #[error("Task admission is closed")]
    Closed,
    #[error(
        "Tasks cannot be submitted inside an #[on(E, every_process)] subscriber or a subscriber triggered by an emit from one; submit from #[on(E)], #[on(E, durable)] or from the code that emits the Event"
    )]
    ForbiddenOrigin,
    #[error("Task linked cancellation was already requested")]
    CancelledBeforeAdmission,
    #[error("no Task executor is registered")]
    NoExecutor,
    #[error("Task input or result declaration exceeds the configured limit")]
    TooLarge,
    #[error("{0}")]
    InvalidTrigger(#[source] TriggerError),
    #[error("{0}")]
    InvalidOptions(#[source] TaskOptionsError),
    #[error("Task idempotency key conflicts with an existing admission")]
    IdempotencyConflict,
    #[error("Task admission timed out waiting for queue capacity")]
    AdmissionTimeout,
    /// 结果保留区仅随 TTL 到期释放，满额时直接拒绝而非阻塞排队。
    #[error(
        "Task result retention is full; raise tasks.results.items or tasks.results.bytes, or shorten tasks.results.ttl"
    )]
    ResultsFull,
    #[error(
        "submit(..).within(..) needs SQL Task storage on the same database as the transaction; Redis storage and the explicit in-memory mode cannot join it, so drop .within(..) or set tasks.storage.url to that database"
    )]
    TransactionUnsupported,
    #[error("Task payload serialization failed")]
    Serialization,
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
}

/// Map 阶段发射子任务或封存子图时的错误。
#[non_exhaustive]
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

/// 查询任务状态时的错误。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskStatusError {
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
    /// 持有节点可达但记录已超出保留期或归属不同声明，无需重试查询。
    #[error("Task instance was not found")]
    NotFound,
    /// 持久化终态记录已超出保留期但尚在墓碑宽限期内，与从未存在的 `NotFound` 区分。
    #[error("Task result has expired")]
    Expired,
}

/// 任务取消、检查点写入、推迟执行与死信控制操作的错误。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskControlError {
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
    #[error("Task control operation timed out")]
    Timeout,
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
    #[error("Task control service is closed")]
    Closed,
    /// 持有节点可达但记录已离开保留期，取消操作无目标对象，无需重试。
    #[error("Task instance was not found")]
    NotFound,
    /// 死信分页大小或清理条数越界，或 `cancel_pending` 的 `limit` 为 0。
    #[error(
        "limit out of range: a dead letter page holds 1..=256 entries and a pending cancel takes a limit of at least 1"
    )]
    InvalidLimit,
    /// 死信重投或清理传入的任务 ID 文本格式非法。
    #[error("{0}")]
    InvalidId(#[source] crate::task::ParseTaskIdError),
    /// `TaskCtx::checkpoint` 编码后超出声明的 `max_input` 或单条记录总容量上限。
    #[error("Task checkpoint exceeds {limit} encoded bytes")]
    TooLarge { limit: usize },
    /// 当前执行尝试已失去存储租约，检查点未写入，记录将交由后续领取重试。
    #[error("Task attempt lost its storage lease")]
    LeaseLost,
    /// 检查点与 `snooze_for` 仅面向 NormalTask 执行尝试，Map 子任务、mapper 与 reducer 调用时拒绝。
    #[error(
        "checkpoint and snooze_for are only available to a Normal Task attempt: this one is a Map child, mapper or reducer"
    )]
    Unsupported,
    /// 已保存的检查点字节无法解码为目标类型。
    #[error("Task checkpoint could not be decoded")]
    Codec,
    /// `TaskCtx::snooze_for` 推迟时长超出 `limit`（上限 30 天）。
    #[error("Task snooze exceeds {limit:?}")]
    SnoozeTooLong { limit: std::time::Duration },
}

/// 读取任务终态输出时的错误。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ResultReadError {
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
    #[error("Task result has expired")]
    ResultExpired,
    #[error("Task result could not be decoded")]
    Codec,
    /// 持有节点可达但记录已彻底回收，区别于仍持有记录元信息但结果已过期的 `ResultExpired`。
    #[error("Task instance was not found")]
    NotFound,
    /// 未能取得持有节点应答，执行结局未知，不替对端伪造终态结论。
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
}

/// 按 ID 回查任务句柄时的错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskLookupError {
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
    #[error("{0}")]
    InvalidId(#[source] crate::task::ParseTaskIdError),
    #[error("Task instance was not found")]
    NotFound,
    /// 持久化终态记录已过保留期但尚处宽限期内，此时不含载荷快照，跳过类型比对。
    #[error("Task result has expired")]
    Expired,
    /// 至少一个集群成员未响应回查，无法排除记录驻留在该节点上的可能。
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
    #[error("Task kind mismatch: expected {expected_kind}, found {actual_kind}")]
    TypeMismatch {
        expected_kind: u64,
        actual_kind: u64,
    },
    /// 声明名称或存储记录信封格式版本与当前任务声明不兼容。
    #[error(
        "Task record format mismatch: declaration {expected_name} cannot read the stored record of {actual_name} (different declaration name or record format version)"
    )]
    SchemaMismatch {
        expected_name: &'static str,
        actual_name: String,
    },
}
