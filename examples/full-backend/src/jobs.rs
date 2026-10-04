use super::access::Operator;
use super::submission::with_client_key;
use super::{AuditEvent, ClientMessage, ServerMessage, ServerMessageType};
use kxed::axum::http::{HeaderMap, StatusCode};
use kxed::prelude::*;
use std::time::{Duration, SystemTime};

const MAX_DELAY_MS: u64 = 60_000;

#[derive(Default, Deserialize)]
pub(super) struct DispatchQuery {
    delay_ms: Option<u64>,
    at: Option<bool>,
}

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 4096,
    max_result = 4096,
    kind = 6100
)]
pub(super) struct DeliverReport {
    uid: String,
    report: String,
}

impl NormalTask for DeliverReport {
    async fn run(self, context: TaskContext) -> std::result::Result<(), String> {
        context
            .app()
            .push(
                Uid(Bytes::from(self.uid)),
                ServerMessage {
                    message_type: ServerMessageType::ReportReady,
                    text: self.report,
                },
            )
            .map_err(|reject| reject.to_string())
    }
}

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 6101
)]
pub(super) struct CronHeartbeat;

impl NormalTask for CronHeartbeat {
    async fn run(self, ctx: TaskContext) -> std::result::Result<(), String> {
        ctx.app()
            .emit(AuditEvent {
                action: format!("cron:{:?}", ctx.origin()),
            })
            .map_err(|reject| reject.to_string())
    }
}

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
    let options = TaskOptions::new(4096).map_err(|error| AppErr::message(error.to_string()))?;
    let options = with_client_key(options, &headers)?;
    let result = match query.delay_ms {
        None => ctx.submit(task, options).await,
        Some(delay_ms) if !(1..=MAX_DELAY_MS).contains(&delay_ms) => {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                format!("delay_ms must be in 1..={MAX_DELAY_MS}"),
            ));
        }
        Some(delay_ms) if query.at.unwrap_or(false) => {
            let at = SystemTime::now() + Duration::from_millis(delay_ms);
            ctx.submit_at(task, at, options).await
        }
        Some(delay_ms) => {
            ctx.submit_after(task, Duration::from_millis(delay_ms), options)
                .await
        }
    };
    result?;
    Ok("queued\n")
}
