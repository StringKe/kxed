use crate::{TaskOptionsError, TriggerError};
use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CronScheduleError {
    #[error("{0}")]
    Storage(crate::storage::TaskStoreError),
    #[error("Cron schedule admission is closed")]
    Closed,
    #[error("EventHandler cannot create a Cron schedule")]
    ForbiddenOrigin,
    #[error("no Task executor is registered")]
    NoExecutor,
    #[error("Cron schedule declaration exceeds its capacity")]
    TooLarge,
    #[error("{0}")]
    InvalidSchedule(TriggerError),
    #[error("{0}")]
    InvalidOptions(TaskOptionsError),
    #[error("Cron schedule admission timed out")]
    AdmissionTimeout,
    #[error("Cron template serialization failed")]
    Serialization,
    /// 本进程没有 scheduling 资格，且集群里没有任何成员接纳这条 schedule：
    /// 它不可能有 owner，返回 Ok 等于交出一个永不触发的 handle。
    #[error("no process in the cluster can own this Cron schedule")]
    NoScheduler,
    #[error("Task storage does not support this Cron task mode")]
    StorageUnsupported,
}

impl From<TaskOptionsError> for CronScheduleError {
    fn from(error: TaskOptionsError) -> Self {
        Self::InvalidOptions(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronLookupError {
    Storage(crate::storage::TaskStoreError),
    NotFound,
    TypeMismatch {
        expected_kind: u16,
        actual_kind: u16,
    },
    SchemaMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronControlError {
    Storage(crate::storage::TaskStoreError),
    Unavailable,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronReadError {
    Storage(crate::storage::TaskStoreError),
    InvalidLimit,
    InvalidCursor,
    Unavailable,
    Closed,
}

macro_rules! display_debug {
    ($type:ty) => {
        impl Display for $type {
            fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "{self:?}")
            }
        }

        impl std::error::Error for $type {}
    };
}

display_debug!(CronLookupError);
display_debug!(CronControlError);
display_debug!(CronReadError);
