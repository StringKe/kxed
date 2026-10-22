use crate::{ChildKey, TaskOptionsError};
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
    #[error("Cron misfire and overlap policies require Task storage; explicit in-memory mode accepts only the defaults CronMisfire::Latest and CronOverlap::Allow")]
    CronPolicyNeedsStorage,
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskSubmitError {
    #[error("Task admission is closed")]
    Closed,
    #[error("Tasks cannot be submitted inside an #[on(E, every_process)] subscriber or a subscriber triggered by an emit from one; submit from #[on(E)], #[on(E, durable)] or from the code that emits the Event")]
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
    /// 结果保留区只在 retention 到期时腾出，排队等待只会把「满」报成超时。
    #[error("Task result retention is full; raise tasks.results.items or tasks.results.bytes, or shorten tasks.results.ttl")]
    ResultsFull,
    #[error("submit(..).within(..) needs SQL Task storage on the same database as the transaction; Redis storage and the explicit in-memory mode cannot join it, so drop .within(..) or set tasks.storage.url to that database")]
    TransactionUnsupported,
    #[error("Task payload serialization failed")]
    Serialization,
    #[error("{0}")]
    Storage(#[source] crate::storage::TaskStoreError),
}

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

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskStatusError {
    #[error("{0}")]
    Storage(#[source] crate::storage::TaskStoreError),
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
    /// owner 可达但记录已离开 retention，或同一 id 换成了别的声明。与
    /// `OwnerUnavailable` 分开才能让调用方知道「不用再问了」。
    #[error("Task instance was not found")]
    NotFound,
    /// 持久存储里的终态记录已过保留期、仍在宽限期内：记录确实存在过，与从未存在的 `NotFound` 分开。
    #[error("Task result has expired")]
    Expired,
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskControlError {
    #[error("{0}")]
    Storage(#[source] crate::storage::TaskStoreError),
    #[error("Task control operation timed out")]
    Timeout,
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
    #[error("Task control service is closed")]
    Closed,
    /// owner 可达但记录已离开 retention：这次取消没有作用对象，与 owner 失联
    /// 是两回事，调用方不该据此重试。
    #[error("Task instance was not found")]
    NotFound,
    /// 死信的 `limit` 或 `purge_dead` 的 id 数不在 1..=`MAX_DEAD_LETTER_PAGE`（`purge_dead` 允许 0 个），或 `cancel_pending` 的 `limit` 为 0。
    #[error("limit out of range: a dead letter page holds 1..=256 entries and a pending cancel takes a limit of at least 1")]
    InvalidLimit,
    /// `requeue_dead` 与 `purge_dead` 收到的 id 文本不合法。
    #[error("{0}")]
    InvalidId(#[source] crate::ParseTaskIdError),
    /// `TaskCtx::checkpoint` 的进度编码后超过声明的 `max_input`，或连同输入放不进一条记录。
    #[error("Task checkpoint exceeds {limit} encoded bytes")]
    TooLarge { limit: usize },
    /// 这次 attempt 已不再持有记录的租约，进度没有写入；记录会交给下一次领取。
    #[error("Task attempt lost its storage lease")]
    LeaseLost,
    /// 只有领取记录的进程里执行的 Normal Task 能写检查点或推迟自己；Map child、mapper、reducer 与转发到别的进程执行的 attempt 不能。
    #[error("checkpoint and snooze_for need the attempt to run in the process that holds it: this one is a Map child, mapper or reducer, or was forwarded to another process (a Task with .affinity(..), or the explicit in-memory mode with more than one process); use persistent Task storage without affinity for Tasks that checkpoint or snooze")]
    Unsupported,
    /// 读回的进度解不成调用方给的类型。
    #[error("Task checkpoint could not be decoded")]
    Codec,
    /// `TaskCtx::snooze_for` 的时长超过 `limit`（30 天）。
    #[error("Task snooze exceeds {limit:?}")]
    SnoozeTooLong { limit: std::time::Duration },
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ResultReadError {
    #[error("{0}")]
    Storage(#[source] crate::storage::TaskStoreError),
    #[error("Task result has expired")]
    ResultExpired,
    #[error("Task result could not be decoded")]
    Codec,
    /// owner 可达但记录已离开 retention：与 `ResultExpired` 区分，后者表示
    /// owner 仍持有这条记录、只是结果已过期。
    #[error("Task instance was not found")]
    NotFound,
    /// 控制请求没有拿到 owner 的应答。执行结果因此未知，既不是终态 `Lost`
    /// 也不是任何 outcome：本进程不为别的 coordinator 提交结论。
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskLookupError {
    #[error("{0}")]
    Storage(#[source] crate::storage::TaskStoreError),
    #[error("{0}")]
    InvalidId(#[source] crate::ParseTaskIdError),
    #[error("Task instance was not found")]
    NotFound,
    /// 持久存储里的终态记录已过保留期、仍在宽限期内；记录无快照可比对，不做类型校验。
    #[error("Task result has expired")]
    Expired,
    /// 至少有一个成员没有给出结论。`NotFound` 要求全部成员都回答「没有」，
    /// 问不到的成员上可能正好有这条记录，把它写成不存在就是在编造事实。
    #[error("Task owner is unavailable")]
    OwnerUnavailable,
    #[error("Task kind mismatch: expected {expected_kind}, found {actual_kind}")]
    TypeMismatch {
        expected_kind: u64,
        actual_kind: u64,
    },
    /// 声明名相同时，差别在记录格式版本（`capabilities/task/STORAGE.md`），不在声明。
    #[error("Task record format mismatch: declaration {expected_name} cannot read the stored record of {actual_name} (different declaration name or record format version)")]
    SchemaMismatch {
        expected_name: &'static str,
        actual_name: String,
    },
}
