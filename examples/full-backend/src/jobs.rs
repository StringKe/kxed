use super::{AuditEvent, ClientMessage, ServerMessage, ServerMessageType};
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use std::time::{Duration, SystemTime};

const MAX_DELAY_MS: u64 = 60_000;

#[derive(Default, Deserialize)]
#[serde(crate = "kxed::serde")]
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
    fn run(self, context: TaskContext) -> TaskFuture<'static, std::result::Result<(), String>> {
        Box::pin(async move {
            context
                .app()
                .push(
                    Uid(Bytes::from(self.uid)),
                    ServerMessage {
                        message_type: ServerMessageType::ReportReady,
                        text: self.report,
                    },
                )
                .map_err(|reject| format!("{reject:?}"))
        })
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
    fn run(self, ctx: TaskContext) -> TaskFuture<'static, std::result::Result<(), String>> {
        Box::pin(async move {
            AuditEvent {
                action: format!("cron:{:?}", ctx.origin()),
            }
            .emit()
            .map_err(|reject| format!("{reject:?}"))
        })
    }
}

pub(super) async fn dispatch_report(
    Path(user): Path<String>,
    Query(query): Query<DispatchQuery>,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> std::result::Result<&'static str, AppErr> {
    let service = ctx
        .state::<TaskService>()
        .ok_or_else(|| AppErr::message("TaskService unavailable"))?;
    let task = DeliverReport {
        uid: user,
        report: message.text,
    };
    let options = TaskOptions::new(4096).map_err(|error| AppErr::message(error.to_string()))?;
    let result = match query.delay_ms {
        None => task.submit(&service, options).await,
        Some(delay_ms) if delay_ms > MAX_DELAY_MS => {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                format!("delay_ms must be in 0..={MAX_DELAY_MS}"),
            ));
        }
        Some(delay_ms) if query.at.unwrap_or(false) => {
            let at = SystemTime::now() + Duration::from_millis(delay_ms);
            task.submit_at(&service, at, options).await
        }
        Some(delay_ms) => {
            task.submit_after(&service, Duration::from_millis(delay_ms), options)
                .await
        }
    };
    result.map_err(task_error)?;
    Ok("queued\n")
}

fn task_error(error: kxed::TaskSubmitError) -> AppErr {
    let status = if error == kxed::TaskSubmitError::StorageUnsupported {
        StatusCode::NOT_IMPLEMENTED
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    AppErr::new(status, error.to_string())
}
