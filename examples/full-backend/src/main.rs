mod access;
mod compute;
mod cron_api;
mod jobs;
mod openapi;
mod resources;
mod rooms;
mod submission;
mod tasks_api;
#[cfg(test)]
mod tests;

use access::Operator;
use kxed::prelude::*;
use kxed::{tracing, Bytes, BytesMut};
use std::sync::atomic::{AtomicU64, Ordering};

static AUDIT_EVENTS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Deserialize, Serialize, utoipa::ToSchema)]
struct ClientMessage {
    text: String,
}

#[event]
#[derive(Debug)]
struct ServerMessage {
    message_type: ServerMessageType,
    text: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
enum ServerMessageType {
    #[serde(rename = "report.ready")]
    ReportReady,
    #[serde(rename = "http.push")]
    HttpPush,
    #[serde(rename = "http.broadcast")]
    HttpBroadcast,
    #[serde(rename = "chat.posted")]
    ChatPosted,
    #[serde(rename = "room.settled")]
    RoomSettled,
}

#[event]
#[derive(Debug)]
struct AuditEvent {
    action: String,
}

#[on(AuditEvent)]
async fn record_audit(_event: AuditEvent) {
    AUDIT_EVENTS.fetch_add(1, Ordering::Relaxed);
}

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let runtime = App::exit_on_config_error(resources::load_runtime())?;
    build_app(runtime)?.run().await
}

fn build_app(runtime: RuntimeConfig) -> kxed::Result<App> {
    let app = App::new()
        .version(env!("CARGO_PKG_VERSION"))
        .runtime_config(runtime)
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/audit", post(emit_audit))
                .route("/compute", post(compute::compute_report))
                .route("/jobs/{uid}", post(jobs::dispatch_report))
                .route("/tasks/sleep", post(tasks_api::submit_sleep))
                .route(
                    "/tasks/{id}",
                    get(tasks_api::task_status).delete(tasks_api::cancel_task),
                )
                .route("/tasks/{id}/result", get(tasks_api::task_result))
                .route("/cron/tick", post(cron_api::create_tick_schedule))
                .route("/cron/{id}", delete(cron_api::cancel_schedule))
                .route("/rooms/{room}", get(rooms::snapshot))
                .route("/rooms/{room}/score", post(rooms::score))
                .route("/push/{uid}", post(push_to_user))
                .route("/broadcast/{topic}", post(broadcast_to_topic));
        })
        .axum_router(openapi::router())
        .cron(
            jobs::CronHeartbeat,
            CronSchedule::parse("0/30 * * * * *")?,
            TaskOptions::default(),
        )
        .ws("/ws", websocket)
        .tcp("main", TcpService::new(tcp))
        .udp("main", UdpService::new(udp))
        .metrics_renderer(|| {
            format!(
                "# TYPE full_backend_audit_events_total counter\nfull_backend_audit_events_total {}\n# TYPE full_backend_cron_ticks_total counter\nfull_backend_cron_ticks_total {}\n",
                AUDIT_EVENTS.load(Ordering::Relaxed),
                cron_api::ticks(),
            )
        });
    Ok(access::install(resources::install(app)))
}

#[utoipa::path(get, path = "/", tag = "service", responses((status = 200, description = "Plain-text banner", body = String)))]
async fn index() -> &'static str {
    "kxed full backend: HTTP + WebSocket + TCP + UDP + Task + Event\n"
}

#[utoipa::path(
    post, path = "/audit", tag = "events", request_body = ClientMessage,
    responses((status = 200, description = "Event accepted for local subscribers", body = String)),
)]
async fn emit_audit(
    _operator: Operator,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> std::result::Result<String, AppErr> {
    ctx.emit(AuditEvent {
        action: message.text,
    })?;
    Ok(format!(
        "accepted; local audit count={}\n",
        AUDIT_EVENTS.load(Ordering::Relaxed)
    ))
}

#[utoipa::path(
    post, path = "/push/{uid}", tag = "events", request_body = ClientMessage,
    params(("uid" = String, Path, description = "WebSocket uid bound from a JWT subject")),
    responses(
        (status = 200, description = "Delivered to the uid's connection", body = String),
        (status = 404, description = "No connection is bound to the uid"),
    ),
)]
async fn push_to_user(
    _operator: Operator,
    Path(user): Path<String>,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> std::result::Result<&'static str, AppErr> {
    ctx.push(
        Uid(Bytes::from(user)),
        ServerMessage {
            message_type: ServerMessageType::HttpPush,
            text: message.text,
        },
    )
    .await?;
    Ok("accepted\n")
}

#[utoipa::path(
    post, path = "/broadcast/{topic}", tag = "events", request_body = ClientMessage,
    params(("topic" = String, Path, description = "Topic joined by WebSocket connections")),
    responses((status = 200, description = "Broadcast accepted", body = String)),
)]
async fn broadcast_to_topic(
    _operator: Operator,
    Path(topic): Path<String>,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> std::result::Result<&'static str, AppErr> {
    let event = ServerMessage {
        message_type: ServerMessageType::HttpBroadcast,
        text: message.text,
    };
    match ctx.broadcast(&topic, event) {
        Ok(()) => {}
        Err(BroadcastError::PartiallyDelivered(reason)) => {
            tracing::warn!(%reason, %topic, "broadcast partially delivered");
        }
        Err(error) => return Err(error.into()),
    }
    Ok("accepted\n")
}

/// uid 只取已验证 JWT 的 subject，客户端无法在帧里声称别人的 uid。
async fn websocket(mut socket: Ws) -> std::result::Result<(), AppErr> {
    let identity = socket.identity().ok_or_else(AppErr::unauthorized)?;
    socket.bind(Uid(Bytes::copy_from_slice(identity.subject().as_bytes())))?;
    socket.join("lobby")?;
    socket.send_bytes(Bytes::from_static(b"bound to uid and joined lobby"))?;

    while let Some(frame) = socket.recv().await? {
        let message: ClientMessage = frame.json()?;
        let event = ServerMessage {
            message_type: ServerMessageType::ChatPosted,
            text: message.text,
        };
        if let Err(error) = socket.broadcast("lobby", event) {
            tracing::warn!(%error, "lobby broadcast was not fully delivered");
        }
    }
    Ok(())
}

async fn tcp(mut socket: Tcp) -> std::result::Result<(), AppErr> {
    let Some(login) = socket.recv().await? else {
        return Ok(());
    };
    socket.bind(claimed_uid(b"tcp:", &login))?;

    while let Some(frame) = socket.recv().await? {
        socket.send_bytes(frame)?;
    }
    Ok(())
}

async fn udp(packet: Udp) -> std::result::Result<(), AppErr> {
    packet.bind(claimed_uid(b"udp:", packet.bytes()))?;
    packet.reply_bytes(packet.bytes().clone())?;
    Ok(())
}

/// TCP、UDP 登录没有凭据，声称的 uid 放进独立前缀，不能冒领 WebSocket 上由 JWT 证明的 uid。
fn claimed_uid(scheme: &[u8], login: &[u8]) -> Uid {
    let mut uid = BytesMut::with_capacity(scheme.len() + login.len());
    uid.extend_from_slice(scheme);
    uid.extend_from_slice(login);
    Uid(uid.freeze())
}
