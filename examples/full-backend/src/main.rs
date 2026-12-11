mod access;
mod compute;
mod cron_api;
mod jobs;
mod ledger;
mod notice;
mod openapi;
mod rates;
mod reports;
mod resources;
mod rooms;
mod tasks_api;
#[cfg(test)]
mod tests;

use kxed::http::extract::IdempotencyKeyHeader;
use kxed::net::{Tcp, TcpService, Udp, UdpService, Ws};
use kxed::plugins::openapi::{routes, utoipa};
use kxed::prelude::*;
use kxed::tracing;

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
    kxed::metrics::counter!("full_backend_audit_events_total").increment(1);
}

const CRON_ACTION_PREFIX: &str = "cron:";

/// `source` 把 Cron 心跳发出的事件与请求发出的分开计数，按请求发射对账时不混入定时触发。
#[on(AuditEvent, every_process)]
async fn count_audit_in_every_process(event: AuditEvent) {
    let source = if event.action.starts_with(CRON_ACTION_PREFIX) {
        "cron"
    } else {
        "request"
    };
    kxed::metrics::counter!("full_backend_audit_every_process_total", "source" => source)
        .increment(1);
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    build_app(resources::config_loader())?.run().await
}

fn build_app(loader: ConfigLoader) -> kxed::Result<App> {
    let app = App::new()
        .version(env!("CARGO_PKG_VERSION"))
        .config(access::require_auth(loader)?)
        .routes(|router| {
            router.api(routes!(index)).group("", |operator| {
                operator
                    .layer(kxed::axum::middleware::from_fn(access::require_operator))
                    .api(routes!(emit_audit))
                    .api(routes!(ledger::audit_deliveries))
                    .api(routes!(compute::compute_report))
                    .api(routes!(jobs::dispatch_report))
                    .api(routes!(tasks_api::submit_sleep))
                    .api(routes!(tasks_api::task_status, tasks_api::cancel_task))
                    .api(routes!(tasks_api::task_result))
                    .api(routes!(cron_api::create_tick_schedule))
                    .api(routes!(cron_api::cancel_schedule))
                    .api(routes!(ledger::cron_runs))
                    .api(routes!(rooms::snapshot))
                    .api(routes!(rooms::score))
                    .api(routes!(rooms::reconcile::reconcile))
                    .api(routes!(notice::notify_user, notice::inbox))
                    .api(routes!(push_to_user))
                    .api(routes!(broadcast_to_topic));
            });
        })
        .plugin(openapi::plugin())
        .cron("0/30 * * * * *", jobs::CronHeartbeat)
        .ws("/ws", websocket)
        .tcp("main", TcpService::new(tcp))
        .udp("main", UdpService::new(udp));
    let app = reports::install(rates::install(app));
    Ok(access::install(resources::install(app)))
}

#[utoipa::path(get, path = "/", tag = "service", responses((status = 200, description = "Plain-text banner", body = String)))]
async fn index() -> &'static str {
    "kxed full backend: HTTP + WebSocket + TCP + UDP + Task + Event\n"
}

#[utoipa::path(
    post, path = "/audit", tag = "events", request_body = ClientMessage,
    params(("idempotency-key" = Option<String>, Header, description = "Client idempotency key of the event")),
    responses(
        (status = 200, description = "Event accepted for every durable and local subscriber", body = String),
        (status = 503, description = "Task storage is temporarily unavailable; nothing was admitted"),
        (status = 504, description = "Admission is unconfirmed or partial; resend with the same key"),
    ),
)]
async fn emit_audit(
    key: Option<IdempotencyKeyHeader>,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> Result<&'static str, AppErr> {
    ctx.emit(AuditEvent {
        action: message.text,
    })
    .maybe_key(key)
    .await?;
    Ok("accepted\n")
}

#[utoipa::path(
    post, path = "/push/{uid}", tag = "events", request_body = ClientMessage,
    params(("uid" = String, Path, description = "WebSocket uid `<guard>:<subject>` bound from a verified JWT")),
    responses(
        (status = 200, description = "Delivered to the uid's connection", body = String),
        (status = 404, description = "No connection is bound to the uid"),
    ),
)]
async fn push_to_user(
    Path(user): Path<String>,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> Result<&'static str, AppErr> {
    let online = ctx
        .push(
            user,
            ServerMessage {
                message_type: ServerMessageType::HttpPush,
                text: message.text,
            },
        )
        .await?;
    if !online {
        return Err(kxed::error::Reject::NoRoute.into());
    }
    Ok("accepted\n")
}

#[utoipa::path(
    post, path = "/broadcast/{topic}", tag = "events", request_body = ClientMessage,
    params(("topic" = String, Path, description = "Topic joined by WebSocket connections")),
    responses((status = 200, description = "Broadcast accepted", body = String)),
)]
async fn broadcast_to_topic(
    Path(topic): Path<String>,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> Result<&'static str, AppErr> {
    let event = ServerMessage {
        message_type: ServerMessageType::HttpBroadcast,
        text: message.text,
    };
    ctx.broadcast(&topic, event).await?;
    Ok("accepted\n")
}

/// uid 只取已验证 JWT 的 guard 与 subject，客户端无法在帧里声称别人的 uid。
async fn websocket(mut socket: Ws) -> Result<(), AppErr> {
    let identity = socket.require_identity().await?;
    socket.bind(identity.uid())?;
    socket.join("lobby")?;
    socket.send_bytes(Bytes::from_static(b"bound to uid and joined lobby"))?;

    while let Some(frame) = socket.recv().await? {
        let message: ClientMessage = frame.json()?;
        let event = ServerMessage {
            message_type: ServerMessageType::ChatPosted,
            text: message.text,
        };
        if let Err(error) = socket.broadcast("lobby", event).await {
            tracing::warn!(%error, "lobby broadcast was rejected by every target");
        }
    }
    Ok(())
}

/// 第一帧是与 HTTP 同一把部署密钥签发的 JWT，验过才 bind；验不过的连接照常 echo，但 `push` 找不到它。
async fn tcp(mut socket: Tcp) -> Result<(), AppErr> {
    let Some(login) = socket.recv().await? else {
        return Ok(());
    };
    if let Some(subject) = access::verified_subject(&socket, &login) {
        socket.bind(format!("tcp:{subject}"))?;
    }

    while let Some(frame) = socket.recv().await? {
        socket.send_bytes(frame)?;
    }
    Ok(())
}

/// 来源地址可以伪造：数据报带验过的 JWT 才 bind 并解除 3 倍回复预算，否则只在预算内 echo。
async fn udp(packet: Udp) -> Result<(), AppErr> {
    if let Some(subject) = access::verified_subject(&packet, packet.bytes()) {
        packet.bind(format!("udp:{subject}"))?;
    }
    packet.reply_bytes(packet.bytes().clone())?;
    Ok(())
}
