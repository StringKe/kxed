use super::class::INTERNAL;
use super::{
    MapEmitError, ResultReadError, TaskControlError, TaskLookupError, TaskStatusError,
    TaskSubmitError,
};
use crate::task::storage::TaskStoreError;
use crate::task::{
    CronControlError, CronLookupError, CronReadError, CronScheduleError, CronTriggerError,
};
use kxed_core::{call_failure_status, AppErr, CallFailure, StatusCode};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 存储损坏、schema 不符这类持续性错误每个请求都会再犯一次，日志按窗口限频，响应不受影响。
const LOG_WINDOW: Duration = Duration::from_secs(10);
static LOGGED: Mutex<Option<(Instant, u64)>> = Mutex::new(None);

/// 状态按 `CallFailure` 分类推导：可重试的 503，其余用 `permanent`。
pub(super) fn respond(
    error: &dyn CallFailure,
    permanent: StatusCode,
    message: impl Into<String>,
) -> AppErr {
    if error.code() == INTERNAL {
        return internal(error, error);
    }
    AppErr::new(call_failure_status(error, permanent), message)
        .with_code(error.code())
        .with_failure(error)
}

/// 内部错误的原文可能带存储细节，只写日志；响应体固定为 `internal error`，分类取 `failure` 的。
fn internal(error: &dyn std::error::Error, failure: &dyn CallFailure) -> AppErr {
    let now = Instant::now();
    let mut logged = LOGGED.lock().unwrap_or_else(PoisonError::into_inner);
    match logged.as_mut() {
        Some((at, suppressed)) if now.saturating_duration_since(*at) < LOG_WINDOW => {
            *suppressed += 1;
        }
        _ => {
            let suppressed = logged.map_or(0, |(_, suppressed)| suppressed);
            *logged = Some((now, 0));
            tracing::error!(%error, suppressed, "Task request failed with an internal error");
        }
    }
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
        .with_code(INTERNAL)
        .with_failure(failure)
}

pub(super) fn storage(outer: &dyn CallFailure, error: &TaskStoreError) -> AppErr {
    let (permanent, message) = match error {
        TaskStoreError::CommitUnknown(_) | TaskStoreError::CronCommitUnknown(_) => (
            StatusCode::GATEWAY_TIMEOUT,
            "task commit outcome is unknown".to_owned(),
        ),
        TaskStoreError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Task storage is unavailable".to_owned(),
        ),
        TaskStoreError::Overloaded => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Task storage is overloaded".to_owned(),
        ),
        TaskStoreError::IdempotencyConflict => (StatusCode::CONFLICT, error.to_string()),
        TaskStoreError::TransactionWrongDatabase => {
            (StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
        }
        _ => return internal(error, outer),
    };
    let response = respond(outer, permanent, message);
    match error {
        TaskStoreError::CommitUnknown(id) => response.with_detail("task_id", id.to_string()),
        TaskStoreError::CronCommitUnknown(id) => {
            response.with_detail("schedule_id", id.to_string())
        }
        _ => response,
    }
}

impl From<TaskSubmitError> for AppErr {
    fn from(error: TaskSubmitError) -> Self {
        let permanent = match &error {
            TaskSubmitError::Storage(store) => return storage(&error, store),
            TaskSubmitError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            // 配置违规的 options code 是 `task_internal`，`respond` 改走 500。
            TaskSubmitError::InvalidTrigger(_) | TaskSubmitError::InvalidOptions(_) => {
                StatusCode::BAD_REQUEST
            }
            TaskSubmitError::IdempotencyConflict | TaskSubmitError::CancelledBeforeAdmission => {
                StatusCode::CONFLICT
            }
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        respond(&error, permanent, error.to_string())
    }
}

impl From<MapEmitError> for AppErr {
    fn from(error: MapEmitError) -> Self {
        let permanent = match &error {
            MapEmitError::DuplicateKey(_)
            | MapEmitError::Sealed
            | MapEmitError::AlreadySealed
            | MapEmitError::Cancelled => StatusCode::CONFLICT,
            MapEmitError::Closed => StatusCode::GATEWAY_TIMEOUT,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        respond(&error, permanent, error.to_string())
    }
}

impl From<TaskStatusError> for AppErr {
    fn from(error: TaskStatusError) -> Self {
        let permanent = match &error {
            TaskStatusError::Storage(store) => return storage(&error, store),
            TaskStatusError::NotFound => StatusCode::NOT_FOUND,
            TaskStatusError::Expired => StatusCode::GONE,
            TaskStatusError::OwnerUnavailable => StatusCode::INTERNAL_SERVER_ERROR,
        };
        respond(&error, permanent, error.to_string())
    }
}

impl From<TaskControlError> for AppErr {
    fn from(error: TaskControlError) -> Self {
        let permanent = match &error {
            TaskControlError::Storage(store) => return storage(&error, store),
            TaskControlError::Timeout => StatusCode::GATEWAY_TIMEOUT,
            TaskControlError::NotFound => StatusCode::NOT_FOUND,
            TaskControlError::InvalidLimit
            | TaskControlError::InvalidId(_)
            | TaskControlError::SnoozeTooLong { .. } => StatusCode::BAD_REQUEST,
            TaskControlError::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            TaskControlError::OwnerUnavailable
            | TaskControlError::Closed
            | TaskControlError::LeaseLost
            | TaskControlError::Unsupported
            | TaskControlError::Codec => StatusCode::INTERNAL_SERVER_ERROR,
        };
        respond(&error, permanent, error.to_string())
    }
}

impl From<ResultReadError> for AppErr {
    fn from(error: ResultReadError) -> Self {
        let permanent = match &error {
            ResultReadError::Storage(store) => return storage(&error, store),
            ResultReadError::ResultExpired => StatusCode::GONE,
            ResultReadError::NotFound => StatusCode::NOT_FOUND,
            ResultReadError::OwnerUnavailable | ResultReadError::Codec => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        respond(&error, permanent, error.to_string())
    }
}

impl From<TaskLookupError> for AppErr {
    fn from(error: TaskLookupError) -> Self {
        let (permanent, message) = match &error {
            TaskLookupError::Storage(store) => return storage(&error, store),
            TaskLookupError::Expired => (StatusCode::GONE, error.to_string()),
            TaskLookupError::InvalidId(_) => (StatusCode::BAD_REQUEST, error.to_string()),
            // 类型、声明名或记录格式不符对调用方等同于这个 id 下没有它要的 Task，细节不进响应体。
            TaskLookupError::NotFound
            | TaskLookupError::TypeMismatch { .. }
            | TaskLookupError::SchemaMismatch { .. } => (
                StatusCode::NOT_FOUND,
                "Task instance was not found".to_owned(),
            ),
            TaskLookupError::OwnerUnavailable => {
                (StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
            }
        };
        respond(&error, permanent, message)
    }
}

impl From<CronScheduleError> for AppErr {
    fn from(error: CronScheduleError) -> Self {
        let permanent = match &error {
            CronScheduleError::Storage(store) => return storage(&error, store),
            CronScheduleError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            CronScheduleError::InvalidSchedule(_) | CronScheduleError::InvalidOptions(_) => {
                StatusCode::BAD_REQUEST
            }
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        respond(&error, permanent, error.to_string())
    }
}

impl From<CronLookupError> for AppErr {
    fn from(error: CronLookupError) -> Self {
        match &error {
            CronLookupError::Storage(store) => storage(&error, store),
            CronLookupError::InvalidId(_) => {
                respond(&error, StatusCode::BAD_REQUEST, error.to_string())
            }
            CronLookupError::NotFound
            | CronLookupError::TypeMismatch { .. }
            | CronLookupError::SchemaMismatch => {
                respond(&error, StatusCode::NOT_FOUND, "Cron schedule was not found")
            }
            CronLookupError::Closed => {
                respond(&error, StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
            }
        }
    }
}

impl From<CronControlError> for AppErr {
    fn from(error: CronControlError) -> Self {
        match &error {
            CronControlError::Storage(store) => storage(&error, store),
            CronControlError::Unavailable | CronControlError::Closed => {
                respond(&error, StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
            }
        }
    }
}

impl From<CronReadError> for AppErr {
    fn from(error: CronReadError) -> Self {
        let permanent = match &error {
            CronReadError::Storage(store) => return storage(&error, store),
            CronReadError::InvalidLimit | CronReadError::InvalidCursor => StatusCode::BAD_REQUEST,
            CronReadError::UnknownTask(_) => StatusCode::NOT_FOUND,
            CronReadError::Unavailable | CronReadError::Closed => StatusCode::INTERNAL_SERVER_ERROR,
        };
        respond(&error, permanent, error.to_string())
    }
}

impl From<CronTriggerError> for AppErr {
    fn from(error: CronTriggerError) -> Self {
        match error {
            CronTriggerError::Lookup(error) => error.into(),
            CronTriggerError::Submit(error) => error.into(),
            CronTriggerError::ProcessLocal => {
                respond(&error, StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
            }
        }
    }
}
