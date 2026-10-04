use super::{ResultReadError, TaskControlError, TaskLookupError, TaskStatusError, TaskSubmitError};
use crate::storage::TaskStoreError;
use crate::{CronControlError, CronLookupError, CronReadError, CronScheduleError};
use kxed_core::{AppErr, StatusCode};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 存储损坏、schema 不符这类持续性错误每个请求都会再犯一次，日志按窗口限频，响应不受影响。
const LOG_WINDOW: Duration = Duration::from_secs(10);
static LOGGED: Mutex<Option<(Instant, u64)>> = Mutex::new(None);

fn unavailable(code: &'static str, message: impl Into<String>) -> AppErr {
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message).with_code(code)
}

fn coded(status: StatusCode, code: &'static str, message: impl Into<String>) -> AppErr {
    AppErr::new(status, message).with_code(code)
}

/// 内部错误的原文可能带存储细节，只写日志；响应体固定为 `internal error`。
fn internal(error: &dyn std::error::Error) -> AppErr {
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
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error").with_code("task_internal")
}

fn storage(error: TaskStoreError) -> AppErr {
    match error {
        TaskStoreError::CommitUnknown(id) => AppErr::new(
            StatusCode::GATEWAY_TIMEOUT,
            "task commit outcome is unknown",
        )
        .with_code("commit_unknown")
        .with_detail("task_id", id.to_string()),
        TaskStoreError::CronCommitUnknown(id) => AppErr::new(
            StatusCode::GATEWAY_TIMEOUT,
            "task commit outcome is unknown",
        )
        .with_code("commit_unknown")
        .with_detail("schedule_id", id.to_string()),
        TaskStoreError::Unavailable => {
            unavailable("task_storage_unavailable", "Task storage is unavailable")
        }
        TaskStoreError::Overloaded => {
            unavailable("task_storage_overloaded", "Task storage is overloaded")
        }
        TaskStoreError::IdempotencyConflict => coded(
            StatusCode::CONFLICT,
            "task_idempotency_conflict",
            error.to_string(),
        ),
        error => internal(&error),
    }
}

impl From<TaskSubmitError> for AppErr {
    fn from(error: TaskSubmitError) -> Self {
        match error {
            TaskSubmitError::Closed => unavailable("task_closed", error.to_string()),
            TaskSubmitError::NoExecutor => unavailable("task_no_executor", error.to_string()),
            TaskSubmitError::AdmissionTimeout => {
                unavailable("task_admission_timeout", error.to_string())
            }
            TaskSubmitError::ResultsFull => unavailable("task_results_full", error.to_string()),
            TaskSubmitError::TooLarge => coded(
                StatusCode::PAYLOAD_TOO_LARGE,
                "task_too_large",
                error.to_string(),
            ),
            TaskSubmitError::InvalidTrigger(_) => coded(
                StatusCode::BAD_REQUEST,
                "task_invalid_trigger",
                error.to_string(),
            ),
            TaskSubmitError::IdempotencyConflict => coded(
                StatusCode::CONFLICT,
                "task_idempotency_conflict",
                error.to_string(),
            ),
            TaskSubmitError::CancelledBeforeAdmission => {
                coded(StatusCode::CONFLICT, "task_cancelled", error.to_string())
            }
            TaskSubmitError::Storage(error) => storage(error),
            TaskSubmitError::InvalidOptions(_)
            | TaskSubmitError::ForbiddenOrigin
            | TaskSubmitError::TransactionUnsupported
            | TaskSubmitError::Serialization => internal(&error),
        }
    }
}

impl From<TaskStatusError> for AppErr {
    fn from(error: TaskStatusError) -> Self {
        match error {
            TaskStatusError::Storage(error) => storage(error),
            TaskStatusError::OwnerUnavailable => {
                unavailable("task_owner_unavailable", error.to_string())
            }
            TaskStatusError::NotFound => {
                coded(StatusCode::NOT_FOUND, "task_not_found", error.to_string())
            }
            TaskStatusError::Expired => {
                coded(StatusCode::GONE, "task_result_expired", error.to_string())
            }
        }
    }
}

impl From<TaskControlError> for AppErr {
    fn from(error: TaskControlError) -> Self {
        match error {
            TaskControlError::Storage(error) => storage(error),
            TaskControlError::Timeout => coded(
                StatusCode::GATEWAY_TIMEOUT,
                "task_timeout",
                error.to_string(),
            ),
            TaskControlError::OwnerUnavailable => {
                unavailable("task_owner_unavailable", error.to_string())
            }
            TaskControlError::Closed => unavailable("task_closed", error.to_string()),
            TaskControlError::NotFound => {
                coded(StatusCode::NOT_FOUND, "task_not_found", error.to_string())
            }
        }
    }
}

impl From<ResultReadError> for AppErr {
    fn from(error: ResultReadError) -> Self {
        match error {
            ResultReadError::Storage(error) => storage(error),
            ResultReadError::ResultExpired => {
                coded(StatusCode::GONE, "task_result_expired", error.to_string())
            }
            ResultReadError::NotFound => {
                coded(StatusCode::NOT_FOUND, "task_not_found", error.to_string())
            }
            ResultReadError::OwnerUnavailable => {
                unavailable("task_owner_unavailable", error.to_string())
            }
            ResultReadError::Codec => internal(&error),
        }
    }
}

impl From<TaskLookupError> for AppErr {
    fn from(error: TaskLookupError) -> Self {
        match error {
            TaskLookupError::Storage(error) => storage(error),
            TaskLookupError::OwnerUnavailable => {
                unavailable("task_owner_unavailable", error.to_string())
            }
            TaskLookupError::Expired => {
                coded(StatusCode::GONE, "task_result_expired", error.to_string())
            }
            // 类型或版本不符对调用方等同于这个 id 下没有它要的 Task，细节不进响应体。
            TaskLookupError::NotFound
            | TaskLookupError::TypeMismatch { .. }
            | TaskLookupError::SchemaMismatch { .. } => coded(
                StatusCode::NOT_FOUND,
                "task_not_found",
                "Task instance was not found",
            ),
        }
    }
}

impl From<CronScheduleError> for AppErr {
    fn from(error: CronScheduleError) -> Self {
        match error {
            CronScheduleError::Storage(error) => storage(error),
            CronScheduleError::Closed => unavailable("task_closed", error.to_string()),
            CronScheduleError::NoExecutor | CronScheduleError::NoScheduler => {
                unavailable("task_no_executor", error.to_string())
            }
            CronScheduleError::AdmissionTimeout => {
                unavailable("task_admission_timeout", error.to_string())
            }
            CronScheduleError::TooLarge => coded(
                StatusCode::PAYLOAD_TOO_LARGE,
                "task_too_large",
                error.to_string(),
            ),
            CronScheduleError::InvalidSchedule(_) => coded(
                StatusCode::BAD_REQUEST,
                "task_invalid_trigger",
                error.to_string(),
            ),
            CronScheduleError::InvalidOptions(_)
            | CronScheduleError::ForbiddenOrigin
            | CronScheduleError::Serialization => internal(&error),
        }
    }
}

impl From<CronLookupError> for AppErr {
    fn from(error: CronLookupError) -> Self {
        match error {
            CronLookupError::Storage(error) => storage(error),
            CronLookupError::NotFound
            | CronLookupError::TypeMismatch { .. }
            | CronLookupError::SchemaMismatch => coded(
                StatusCode::NOT_FOUND,
                "task_not_found",
                "Cron schedule was not found",
            ),
        }
    }
}

impl From<CronControlError> for AppErr {
    fn from(error: CronControlError) -> Self {
        match error {
            CronControlError::Storage(error) => storage(error),
            CronControlError::Unavailable => {
                unavailable("task_owner_unavailable", error.to_string())
            }
            CronControlError::Closed => unavailable("task_closed", error.to_string()),
        }
    }
}

impl From<CronReadError> for AppErr {
    fn from(error: CronReadError) -> Self {
        match error {
            CronReadError::Storage(error) => storage(error),
            CronReadError::InvalidLimit | CronReadError::InvalidCursor => coded(
                StatusCode::BAD_REQUEST,
                "task_invalid_page",
                error.to_string(),
            ),
            CronReadError::Unavailable => unavailable("task_owner_unavailable", error.to_string()),
            CronReadError::Closed => unavailable("task_closed", error.to_string()),
        }
    }
}
