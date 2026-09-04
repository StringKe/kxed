use crate::{TaskOptionsError, TriggerError};
use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CronScheduleError {
    Closed,
    ForbiddenOrigin,
    NoExecutor,
    TooLarge,
    InvalidSchedule(TriggerError),
    InvalidOptions(TaskOptionsError),
    AdmissionTimeout,
    Serialization,
    /// 本进程没有 scheduling 资格，且集群里没有任何成员接纳这条 schedule：
    /// 它不可能有 owner，返回 Ok 等于交出一个永不触发的 handle。
    NoScheduler,
}

impl Display for CronScheduleError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSchedule(error) => Display::fmt(error, formatter),
            Self::InvalidOptions(error) => Display::fmt(error, formatter),
            error => formatter.write_str(match error {
                Self::Closed => "Cron schedule admission is closed",
                Self::ForbiddenOrigin => "EventHandler cannot create a Cron schedule",
                Self::NoExecutor => "no Task executor is registered",
                Self::TooLarge => "Cron schedule declaration exceeds its capacity",
                Self::AdmissionTimeout => "Cron schedule admission timed out",
                Self::Serialization => "Cron template serialization failed",
                Self::NoScheduler => "no process in the cluster can own this Cron schedule",
                Self::InvalidSchedule(_) | Self::InvalidOptions(_) => unreachable!(),
            }),
        }
    }
}

impl std::error::Error for CronScheduleError {}

impl From<TaskOptionsError> for CronScheduleError {
    fn from(error: TaskOptionsError) -> Self {
        Self::InvalidOptions(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronLookupError {
    NotFound,
    TypeMismatch {
        expected_kind: u16,
        actual_kind: u16,
    },
    SchemaMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronControlError {
    Unavailable,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronReadError {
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
