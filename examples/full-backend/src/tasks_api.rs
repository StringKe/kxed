use crate::access::Operator;
use kxed::axum::http::{HeaderMap, HeaderName};
use kxed::prelude::*;
use kxed::task::{CancelOutcome, TaskHandle, TaskOutcome};
use std::time::Duration;

const MAX_SLEEP_MS: u64 = 60_000;
const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");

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
    status: String,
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
    status: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct SleepTask {
    millis: u64,
}

// 取消由 runtime 终止 future，业务无需重复实现取消轮询。
#[task(max_input = 64, max_result = 64)]
impl NormalTask for SleepTask {
    async fn run(self, _: &TaskCtx) -> Result<u64, AppErr> {
        tokio::time::sleep(Duration::from_millis(self.millis)).await;
        Ok(self.millis)
    }
}

/// 幂等键由客户端给出：按内容派生会把两次正当的相同提交合并成一个 Task。键的长度与字符在 `.await` 时校验。
pub(super) fn client_key(headers: &HeaderMap) -> Result<Option<&str>, AppErr> {
    headers
        .get(IDEMPOTENCY_KEY)
        .map(|value| {
            value
                .to_str()
                .map_err(|_| AppErr::bad_request("idempotency-key must be visible ASCII"))
        })
        .transpose()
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
        return Err(AppErr::bad_request(format!(
            "ms must be in 0..={MAX_SLEEP_MS}"
        )));
    }
    let mut submit = ctx.submit(SleepTask { millis: query.ms });
    if let Some(key) = client_key(&headers)? {
        submit = submit.key(key);
    }
    let handle = submit.await?;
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
        status: status.to_string(),
    }))
}

/// `outcome` 会长轮询到终态，调用方要么先确认状态、要么只对短任务取结果，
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
    let outcome = handle.outcome().await?;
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
            status: Some(status.to_string()),
        },
    };
    Ok(Json(response))
}

async fn task_handle(ctx: &AppCtx, id: &str) -> Result<TaskHandle<SleepTask>, AppErr> {
    Ok(ctx.lookup_task::<SleepTask>(id).await?)
}

const fn plain_outcome(outcome: &'static str) -> OutcomeResponse {
    OutcomeResponse {
        outcome,
        value: None,
    }
}
