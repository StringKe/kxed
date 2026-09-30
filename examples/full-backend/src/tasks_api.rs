use crate::access::Operator;
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::task_storage::TaskStoreError;
use kxed::{
    CancelOutcome, ResultReadError, TaskControlError, TaskId, TaskLookupError, TaskStatus,
    TaskStatusError, TaskSubmitError,
};
use std::str::FromStr;
use std::time::Duration;

const MAX_SLEEP_MS: u64 = 60_000;
const RESULT_BYTES: usize = 64;

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct SleepQuery {
    ms: u64,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct TaskIdResponse {
    id: String,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct StatusResponse {
    status: &'static str,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct OutcomeResponse {
    outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<u64>,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct CancelResponse {
    cancel: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<&'static str>,
}

// 取消由 runtime 终止 future，业务无需重复实现取消轮询。
#[task(
    mode = "normal",
    output = u64,
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 6106
)]
pub(super) struct SleepTask {
    millis: u64,
}

impl NormalTask for SleepTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u64, String>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(self.millis)).await;
            Ok(self.millis)
        })
    }
}

pub(super) async fn submit_sleep(
    _operator: Operator,
    Query(query): Query<SleepQuery>,
    ctx: AppCtx,
) -> Result<Json<TaskIdResponse>, AppErr> {
    if query.ms > MAX_SLEEP_MS {
        return Err(AppErr::new(
            StatusCode::BAD_REQUEST,
            format!("ms must be in 0..={MAX_SLEEP_MS}"),
        ));
    }
    let service = service(&ctx)?;
    let options = TaskOptions::new(RESULT_BYTES)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let handle = SleepTask { millis: query.ms }
        .submit(&service, options)
        .await
        .map_err(submit_error)?;
    Ok(Json(TaskIdResponse {
        id: handle.id().to_string(),
    }))
}

pub(super) async fn task_status(
    _operator: Operator,
    Path(id): Path<String>,
    ctx: AppCtx,
) -> Result<Json<StatusResponse>, AppErr> {
    let handle = task_handle(&ctx, &id).await?;
    let status = handle.status().await.map_err(status_error)?;
    Ok(Json(StatusResponse {
        status: status_name(status),
    }))
}

/// `result` 会长轮询到终态，调用方要么先确认状态、要么只对短任务取结果，
/// 否则会先撞上 security 的 request timeout。
pub(super) async fn task_result(
    _operator: Operator,
    Path(id): Path<String>,
    ctx: AppCtx,
) -> Result<Json<OutcomeResponse>, AppErr> {
    let handle = task_handle(&ctx, &id).await?;
    let outcome = handle.result().await.map_err(result_error)?;
    let response = match outcome.as_ref() {
        TaskOutcome::Succeeded(value) => OutcomeResponse {
            outcome: "succeeded",
            value: Some(*value),
        },
        TaskOutcome::Failed(_) => plain_outcome("failed"),
        TaskOutcome::Cancelled => plain_outcome("cancelled"),
        TaskOutcome::DeadlineExceeded => plain_outcome("deadline_exceeded"),
        TaskOutcome::Lost => plain_outcome("lost"),
    };
    Ok(Json(response))
}

pub(super) async fn cancel_task(
    _operator: Operator,
    Path(id): Path<String>,
    ctx: AppCtx,
) -> Result<Json<CancelResponse>, AppErr> {
    let handle = task_handle(&ctx, &id).await?;
    let response = match handle.cancel().await.map_err(control_error)? {
        CancelOutcome::Cancelled => CancelResponse {
            cancel: "cancelled",
            status: None,
        },
        CancelOutcome::TooLate { status } => CancelResponse {
            cancel: "too_late",
            status: Some(status_name(status)),
        },
    };
    Ok(Json(response))
}

async fn task_handle(ctx: &AppCtx, id: &str) -> Result<TaskHandle<SleepTask>, AppErr> {
    let service = service(ctx)?;
    let Ok(id) = TaskId::from_str(id) else {
        return Err(AppErr::new(StatusCode::BAD_REQUEST, "invalid task id"));
    };
    service.lookup::<SleepTask>(id).await.map_err(lookup_error)
}

pub(super) fn service(ctx: &AppCtx) -> Result<std::sync::Arc<TaskService>, AppErr> {
    ctx.state::<TaskService>()
        .ok_or_else(|| AppErr::message("TaskService unavailable"))
}

const fn plain_outcome(outcome: &'static str) -> OutcomeResponse {
    OutcomeResponse {
        outcome,
        value: None,
    }
}

fn lookup_error(error: TaskLookupError) -> AppErr {
    match error {
        TaskLookupError::Storage(error) => storage_error(error),
        TaskLookupError::NotFound => AppErr::new(StatusCode::NOT_FOUND, "task not found"),
        TaskLookupError::OwnerUnavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "owner unavailable")
        }
        TaskLookupError::TypeMismatch { .. } | TaskLookupError::SchemaMismatch { .. } => {
            AppErr::new(StatusCode::CONFLICT, "task declaration mismatch")
        }
    }
}

fn status_error(error: TaskStatusError) -> AppErr {
    match error {
        TaskStatusError::Storage(error) => storage_error(error),
        TaskStatusError::NotFound => AppErr::new(StatusCode::NOT_FOUND, "task not found"),
        TaskStatusError::OwnerUnavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "owner unavailable")
        }
    }
}

pub(super) fn result_error(error: ResultReadError) -> AppErr {
    match error {
        ResultReadError::Storage(error) => storage_error(error),
        ResultReadError::ResultExpired => AppErr::new(StatusCode::GONE, "task result expired"),
        ResultReadError::NotFound => AppErr::new(StatusCode::NOT_FOUND, "task not found"),
        ResultReadError::OwnerUnavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "owner unavailable")
        }
        ResultReadError::Codec => AppErr::message("task result could not be decoded"),
    }
}

fn control_error(error: TaskControlError) -> AppErr {
    match error {
        TaskControlError::Storage(error) => storage_error(error),
        TaskControlError::Timeout => {
            AppErr::new(StatusCode::GATEWAY_TIMEOUT, "task control timed out")
        }
        TaskControlError::OwnerUnavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "owner unavailable")
        }
        TaskControlError::Closed => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "task control closed")
        }
        TaskControlError::NotFound => AppErr::new(StatusCode::NOT_FOUND, "task not found"),
    }
}

/// 永久性的请求错误用 4xx，避免把同一个非法请求变成客户端与 LB 眼里可重试的 503。
pub(super) fn submit_error(error: TaskSubmitError) -> AppErr {
    let status = match error {
        TaskSubmitError::Storage(error) => return storage_error(error),
        TaskSubmitError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        TaskSubmitError::InvalidTrigger(_) | TaskSubmitError::InvalidOptions(_) => {
            StatusCode::BAD_REQUEST
        }
        TaskSubmitError::IdempotencyConflict => StatusCode::CONFLICT,
        TaskSubmitError::Closed
        | TaskSubmitError::AdmissionTimeout
        | TaskSubmitError::NoExecutor
        | TaskSubmitError::CancelledBeforeAdmission => StatusCode::SERVICE_UNAVAILABLE,
        TaskSubmitError::ForbiddenOrigin | TaskSubmitError::Serialization => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    };
    AppErr::new(status, error.to_string())
}

pub(super) fn storage_error(error: TaskStoreError) -> AppErr {
    let status = match error {
        TaskStoreError::Unavailable
        | TaskStoreError::Overloaded
        | TaskStoreError::CommitUnknown(_)
        | TaskStoreError::CronCommitUnknown(_) => StatusCode::SERVICE_UNAVAILABLE,
        TaskStoreError::IdempotencyConflict => StatusCode::CONFLICT,
        TaskStoreError::UnsupportedBackend
        | TaskStoreError::InvalidRecord
        | TaskStoreError::CorruptRecord
        | TaskStoreError::SchemaMismatch
        | TaskStoreError::InvalidConfig(_)
        | TaskStoreError::BackendMisconfigured(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    AppErr::new(status, error.to_string())
}

const fn status_name(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Scheduled => "scheduled",
        TaskStatus::Queued => "queued",
        TaskStatus::Running => "running",
        TaskStatus::Mapping => "mapping",
        TaskStatus::WaitingChildren => "waiting_children",
        TaskStatus::Reducing => "reducing",
        TaskStatus::Succeeded => "succeeded",
        TaskStatus::Failed => "failed",
        TaskStatus::Cancelled => "cancelled",
        TaskStatus::DeadlineExceeded => "deadline_exceeded",
        TaskStatus::Lost => "lost",
    }
}
