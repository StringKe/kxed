use crate::task::{TaskOptionsError, TriggerError};

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CronScheduleError {
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
    #[error("Cron schedule admission is closed")]
    Closed,
    #[error(
        "a Cron schedule cannot be created inside an #[on(E, every_process)] subscriber or a subscriber triggered by an emit from one; create it from #[on(E)], #[on(E, durable)] or from the code that emits the Event"
    )]
    ForbiddenOrigin,
    #[error("no Task executor is registered")]
    NoExecutor,
    #[error("Cron schedule input or result declaration exceeds the configured limit")]
    TooLarge,
    #[error("{0}")]
    InvalidSchedule(#[source] TriggerError),
    #[error("{0}")]
    InvalidOptions(#[source] TaskOptionsError),
    #[error("Cron schedule admission timed out")]
    AdmissionTimeout,
    #[error("Cron template serialization failed")]
    Serialization,
    /// 本进程没有 scheduling 资格，且集群里没有任何成员接纳这条 schedule：它不可能有 owner，返回 Ok 等于交出一个永不触发的 handle。
    #[error("no process in the cluster can own this Cron schedule")]
    NoScheduler,
    #[error("Cron schedule name must be 1..=256 bytes")]
    InvalidName,
}

impl From<TaskOptionsError> for CronScheduleError {
    fn from(error: TaskOptionsError) -> Self {
        Self::InvalidOptions(error)
    }
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CronLookupError {
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
    #[error("{0}")]
    InvalidId(#[source] super::ParseCronScheduleIdError),
    #[error("Cron schedule was not found")]
    NotFound,
    #[error("Cron schedule kind mismatch: expected {expected_kind}, found {actual_kind}")]
    TypeMismatch {
        expected_kind: u64,
        actual_kind: u64,
    },
    #[error(
        "Cron schedule record does not match this Task declaration (different declaration name or record format version)"
    )]
    SchemaMismatch,
    /// 从 `AppCtx` 查询而应用没有安装 `TaskPlugin`。
    #[error("Cron control service is closed")]
    Closed,
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CronControlError {
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
    /// 本进程已停止触发，集群尚未确认。取消幂等，归 `NotExecuted` 让原样重发收敛到确认，重发不会产生第二次副作用。
    #[error("Cron owner is unavailable; the cancellation is not confirmed cluster-wide")]
    Unavailable,
    #[error("Cron control service is closed")]
    Closed,
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CronReadError {
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
    #[error("Cron page limit is invalid")]
    InvalidLimit,
    #[error("Cron occurrence cursor does not belong to this schedule")]
    InvalidCursor,
    #[error("Cron owner is unavailable")]
    Unavailable,
    #[error("Cron control service is closed")]
    Closed,
    /// 按名字列计划时，名字既不是本 binary 的 Task 声明也不是它的别名。
    #[error("Task {0} is not declared in this binary")]
    UnknownTask(String),
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CronTriggerError {
    #[error("{0}")]
    Lookup(#[source] CronLookupError),
    #[error("{0}")]
    Submit(#[source] crate::task::TaskSubmitError),
    /// 本进程没有共享的 Task 存储（显式内存模式，或缺省存储没有打开）：计划各进程一份，触发不到服务进程的计划。
    #[error(
        "Cron schedules live in this process's memory because Task storage is in-memory or not opened; a command cannot trigger the schedules of serving processes"
    )]
    ProcessLocal,
}

/// 启动对账中途失败。`retired` 是出错前已经取消的计划，调用方要和失败一起报告，否则这些取消无处可查。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{error} ({} schedules already retired)", retired.len())]
pub struct CronReconcileError {
    pub retired: Vec<super::CronScheduleId>,
    #[source]
    pub error: CronControlError,
}
