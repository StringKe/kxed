use crate::access::Operator;
use crate::submission::with_client_key;
use kxed::axum::http::{HeaderMap, StatusCode};
use kxed::prelude::*;
use kxed::{CancelOutcome, TaskId, TaskStatus};
use kxed::{TaskHandle, TaskService};
use std::str::FromStr;
use std::time::Duration;

const MAX_SLEEP_MS: u64 = 60_000;

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct SleepQuery {
    #[param(maximum = 60000)]
    ms: u64,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct TaskIdResponse {
    id: String,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct StatusResponse {
    status: &'static str,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct OutcomeResponse {
    outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<u64>,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct CancelResponse {
    cancel: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<&'static str>,
}

// 取消由 runtime 终止 future，业务无需重复实现取消轮询。
#[task(output = u64, max_input = 64, max_result = 64)]
pub(super) struct SleepTask {
    millis: u64,
}

impl NormalTask for SleepTask {
    async fn run(self, _: &TaskCtx) -> Result<u64, AppErr> {
        tokio::time::sleep(Duration::from_millis(self.millis)).await;
        Ok(self.millis)
    }
}

#[utoipa::path(
    post, path = "/tasks/sleep", tag = "tasks",
    params(SleepQuery, ("idempotency-key" = Option<String>, Header, description = "Client idempotency key")),
    responses((status = 200, body = TaskIdResponse), (status = 400, description = "ms above 60000")),
)]
pub(super) async fn submit_sleep(
    _operator: Operator,
    Query(query): Query<SleepQuery>,
    headers: HeaderMap,
    ctx: AppCtx,
) -> Result<Json<TaskIdResponse>, AppErr> {
    if query.ms > MAX_SLEEP_MS {
        return Err(AppErr::new(
            StatusCode::BAD_REQUEST,
            format!("ms must be in 0..={MAX_SLEEP_MS}"),
        ));
    }
    let options = with_client_key(TaskOptions::default(), &headers)?;
    let handle = ctx.submit(SleepTask { millis: query.ms }, options).await?;
    Ok(Json(TaskIdResponse {
        id: handle.id().to_string(),
    }))
}

#[utoipa::path(
    get, path = "/tasks/{id}", tag = "tasks", params(("id" = String, Path, description = "Task id returned by POST /tasks/sleep")),
    responses((status = 200, body = StatusResponse), (status = 404, description = "Unknown task id")),
)]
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
#[utoipa::path(
    get, path = "/tasks/{id}/result", tag = "tasks",
    summary = "Wait for the task outcome", description = "Long-polls until the task is terminal; check the status first for long tasks to stay within server.http.handler_timeout.", params(("id" = String, Path, description = "Task id returned by POST /tasks/sleep")),
    responses((status = 200, body = OutcomeResponse), (status = 404, description = "Unknown task id")),
)]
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

#[utoipa::path(
    delete, path = "/tasks/{id}", tag = "tasks", params(("id" = String, Path, description = "Task id returned by POST /tasks/sleep")),
    responses((status = 200, body = CancelResponse), (status = 404, description = "Unknown task id")),
)]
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
        .ok_or_else(|| AppErr::internal("TaskService unavailable"))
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
        TaskStatus::Dead => "dead",
    }
}
