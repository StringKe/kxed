mod compute;
mod cron_api;
mod jobs;
mod resources;
mod rooms;
mod tasks_api;

use kxed::prelude::*;
use kxed::Bytes;
use std::sync::atomic::{AtomicU64, Ordering};

static AUDIT_EVENTS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, kxed::serde::Deserialize, kxed::serde::Serialize)]
#[serde(crate = "kxed::serde")]
struct ClientMessage {
    text: String,
}

#[event]
#[derive(Debug)]
struct ServerMessage {
    message_type: ServerMessageType,
    text: String,
}

#[derive(Clone, Copy, Debug, kxed::serde::Deserialize, kxed::serde::Serialize)]
#[serde(crate = "kxed::serde")]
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
    let runtime = resources::load_runtime()?;
    let resource_mode = resources::mode(runtime.repository())?;
    let app = App::new()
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
        .ws("/ws", websocket)
        .on_tcp(tcp)
        .on_udp(udp)
        .events(|events| {
            events.register::<AuditEvent>().register::<ServerMessage>();
        })
        .metrics_renderer(|| {
            format!(
                "# TYPE full_backend_audit_events_total counter\nfull_backend_audit_events_total {}\n# TYPE full_backend_cron_ticks_total counter\nfull_backend_cron_ticks_total {}\n",
                AUDIT_EVENTS.load(Ordering::Relaxed),
                cron_api::ticks(),
            )
        });
    let running = resources::install(app, resource_mode).start().await?;
    if let Some(service) = running.state::<TaskService>() {
        jobs::CronHeartbeat
            .schedule_cron(
                &service,
                CronSchedule::parse("0/30 * * * * *")?,
                TaskOptions::new(64)?,
            )
            .await?;
    }
    wait_stop().await;
    running.shutdown().await?;
    Ok(())
}

async fn wait_stop() {
    #[cfg(unix)]
    {
        let mut sigterm =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(signal) => signal,
                Err(_) => {
                    let _ = tokio::signal::ctrl_c().await;
                    return;
                }
            };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[local]
async fn index() -> &'static str {
    "kxed full backend: HTTP + WebSocket + TCP + UDP + Task + Event\n"
}

async fn emit_audit(Json(message): Json<ClientMessage>) -> std::result::Result<String, AppErr> {
    (AuditEvent {
        action: message.text,
    })
    .emit()
    .map_err(reject)?;
    Ok(format!(
        "accepted; local audit count={}\n",
        AUDIT_EVENTS.load(Ordering::Relaxed)
    ))
}

async fn push_to_user(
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
    .map_err(reject)?;
    Ok("accepted\n")
}

async fn broadcast_to_topic(
    Path(topic): Path<String>,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> std::result::Result<&'static str, AppErr> {
    ctx.broadcast(
        &topic,
        ServerMessage {
            message_type: ServerMessageType::HttpBroadcast,
            text: message.text,
        },
    )
    .map_err(reject)?;
    Ok("accepted\n")
}

async fn websocket(mut socket: Ws, ctx: ConnCtx) -> std::result::Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let login: ClientMessage = first.json()?;
    socket.bind(Uid(Bytes::from(login.text))).map_err(reject)?;
    socket.join("lobby").map_err(reject)?;
    socket
        .send_bytes(Bytes::from_static(b"bound to uid and joined lobby"))
        .map_err(reject)?;

    while let Some(frame) = socket.recv().await? {
        let message: ClientMessage = frame.json()?;
        ctx.broadcast(
            "lobby",
            ServerMessage {
                message_type: ServerMessageType::ChatPosted,
                text: message.text,
            },
        )
        .map_err(reject)?;
    }
    Ok(())
}

async fn tcp(mut socket: Tcp, _ctx: ConnCtx) -> std::result::Result<(), AppErr> {
    let Some(login) = socket.recv().await? else {
        return Ok(());
    };
    socket.bind(Uid(login)).map_err(reject)?;
    socket.join("lobby").map_err(reject)?;

    while let Some(frame) = socket.recv().await? {
        socket.send_bytes(frame).map_err(reject)?;
    }
    Ok(())
}

async fn udp(packet: Datagram, ctx: UdpCtx) -> std::result::Result<(), AppErr> {
    ctx.bind_addr(packet.src, Uid(packet.bytes.clone()))
        .map_err(reject)?;
    ctx.reply_bytes(packet.src, packet.bytes).map_err(reject)
}

fn reject(error: Reject) -> AppErr {
    AppErr::from(error)
}
