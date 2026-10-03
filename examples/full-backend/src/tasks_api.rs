use crate::access::Operator;
use crate::submission::{submit_error, with_client_key, SubmitErr};
use kxed::axum::http::{HeaderMap, StatusCode};
use kxed::prelude::*;
use kxed::{CancelOutcome, TaskId, TaskStatus};
use std::str::FromStr;
use std::time::Duration;

const MAX_SLEEP_MS: u64 = 60_000;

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
    headers: HeaderMap,
    ctx: AppCtx,
) -> Result<Json<TaskIdResponse>, SubmitErr> {
    if query.ms > MAX_SLEEP_MS {
        return Err(AppErr::new(
            StatusCode::BAD_REQUEST,
            format!("ms must be in 0..={MAX_SLEEP_MS}"),
        )
        .into());
    }
    let service = service(&ctx)?;
    let options = with_client_key(TaskOptions::default(), &headers)?;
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
    let status = handle.status().await?;
    Ok(Json(StatusResponse {
        status: status_name(status),
    }))
}

/// `result` 会长轮询到终态，调用方要么先确认状态、要么只对短任务取结果，
/// 否则会先撞上 `server.http.handler_timeout`。
pub(super) async fn task_result(
    _operator: Operator,
    Path(id): Path<String>,
    ctx: AppCtx,
) -> Result<Json<OutcomeResponse>, AppErr> {
    let handle = task_handle(&ctx, &id).await?;
    let outcome = handle.result().await?;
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
    let response = match handle.cancel().await? {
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
    Ok(service.lookup::<SleepTask>(id).await?)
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

pub(super) const fn status_name(status: TaskStatus) -> &'static str {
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
