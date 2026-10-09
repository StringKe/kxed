use super::access::Operator;
use super::tasks_api::client_key;
use super::{AuditEvent, ClientMessage, ServerMessage, ServerMessageType};
use kxed::axum::http::HeaderMap;
use kxed::prelude::*;
use std::time::{Duration, SystemTime};

const MAX_DELAY_MS: u64 = 60_000;

#[derive(Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct DispatchQuery {
    #[param(minimum = 1, maximum = 60000)]
    delay_ms: Option<u64>,
    at: Option<bool>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct DeliverReport {
    uid: String,
    report: String,
}

#[task(max_input = 4096, max_result = 4096)]
impl NormalTask for DeliverReport {
    async fn run(self, ctx: &TaskCtx) -> std::result::Result<(), AppErr> {
        ctx.push(
            self.uid,
            ServerMessage {
                message_type: ServerMessageType::ReportReady,
                text: self.report,
            },
        )
        .await?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct CronHeartbeat;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for CronHeartbeat {
    async fn run(self, ctx: &TaskCtx) -> std::result::Result<(), AppErr> {
        ctx.emit(AuditEvent {
            action: format!("cron:{:?}", ctx.origin()),
        })?;
        Ok(())
    }
}

#[utoipa::path(
    post, path = "/jobs/{uid}", tag = "tasks", request_body = ClientMessage,
    params(
        ("uid" = String, Path, description = "Recipient uid of the report push"),
        ("idempotency-key" = Option<String>, Header, description = "Client idempotency key"),
        DispatchQuery,
    ),
    responses(
        (status = 200, description = "Task queued", body = String),
        (status = 400, description = "delay_ms outside 1..=60000 or malformed idempotency key"),
        (status = 413, description = "Report exceeds the Task input budget"),
    ),
)]
pub(super) async fn dispatch_report(
    _operator: Operator,
    Path(user): Path<String>,
    Query(query): Query<DispatchQuery>,
    headers: HeaderMap,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> std::result::Result<&'static str, AppErr> {
    let task = DeliverReport {
        uid: user,
        report: message.text,
    };
    let mut submit = ctx.submit(task);
    if let Some(key) = client_key(&headers)? {
        submit = submit.key(key);
    }
    submit = match query.delay_ms {
        None => submit,
        Some(delay_ms) if !(1..=MAX_DELAY_MS).contains(&delay_ms) => {
            return Err(AppErr::bad_request(format!(
                "delay_ms must be in 1..={MAX_DELAY_MS}"
            )));
        }
        Some(delay_ms) if query.at.unwrap_or(false) => {
            submit.at(SystemTime::now() + Duration::from_millis(delay_ms))
        }
        Some(delay_ms) => submit.after(Duration::from_millis(delay_ms)),
    };
    submit.await?;
    Ok("queued\n")
}
