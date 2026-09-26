mod access;
mod compute;
mod cron_api;
mod jobs;
mod resources;
mod rooms;
mod tasks_api;
#[cfg(test)]
mod tests;

use access::Operator;
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::{Bytes, BytesMut, Running};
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
    let stop = stop_signal()?;
    let runtime = resources::load_runtime()?;
    let running = build_app(runtime)?.start().await?;
    // Running 的 Drop 只 spawn 收口任务，main 返回后 runtime 随即销毁，drain 不会执行。
    if let Err(error) = schedule_heartbeat(&running).await {
        tracing::error!(error = %error, "heartbeat Cron schedule failed");
        running.shutdown().await?;
        return Err(error);
    }
    stop.await;
    running.shutdown().await?;
    Ok(())
}

fn build_app(runtime: RuntimeConfig) -> kxed::Result<App> {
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
    Ok(access::install(resources::install(app, resource_mode)))
}

async fn schedule_heartbeat(running: &Running) -> kxed::Result<()> {
    if let Some(service) = running.state::<TaskService>() {
        jobs::CronHeartbeat
            .schedule_cron(
                &service,
                CronSchedule::parse("0/30 * * * * *")?,
                TaskOptions::new(64)?,
            )
            .await?;
    }
    Ok(())
}

/// 在 start 之前注册：启动窗口里到达的 SIGTERM 也要走 drain，而不是按默认处置直接终止进程。
fn stop_signal() -> std::io::Result<impl std::future::Future<Output = ()>> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        Ok(async move {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
        })
    }
    #[cfg(not(unix))]
    {
        Ok(async {
            let _ = tokio::signal::ctrl_c().await;
        })
    }
}

#[local]
async fn index() -> &'static str {
    "kxed full backend: HTTP + WebSocket + TCP + UDP + Task + Event\n"
}

async fn emit_audit(
    _operator: Operator,
    Json(message): Json<ClientMessage>,
) -> std::result::Result<String, AppErr> {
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
    .map_err(reject)?;
    Ok("accepted\n")
}

async fn broadcast_to_topic(
    _operator: Operator,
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

/// uid 只取已验证 JWT 的 subject，客户端无法在帧里声称别人的 uid。
async fn websocket(mut socket: Ws, ctx: ConnCtx) -> std::result::Result<(), AppErr> {
    let identity = socket
        .identity()
        .ok_or_else(|| AppErr::new(StatusCode::UNAUTHORIZED, "unauthorized"))?;
    socket
        .bind(Uid(Bytes::copy_from_slice(identity.subject().as_bytes())))
        .map_err(reject)?;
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
    socket.bind(claimed_uid(b"tcp:", &login)).map_err(reject)?;
    socket.join("lobby").map_err(reject)?;

    while let Some(frame) = socket.recv().await? {
        socket.send_bytes(frame).map_err(reject)?;
    }
    Ok(())
}

async fn udp(packet: Datagram, ctx: UdpCtx) -> std::result::Result<(), AppErr> {
    ctx.bind_addr(packet.src, claimed_uid(b"udp:", &packet.bytes))
        .map_err(reject)?;
    ctx.reply_bytes(packet.src, packet.bytes).map_err(reject)
}

/// TCP、UDP 登录没有凭据，声称的 uid 放进独立前缀，不能冒领 WebSocket 上由 JWT 证明的 uid。
fn claimed_uid(scheme: &[u8], login: &[u8]) -> Uid {
    let mut uid = BytesMut::with_capacity(scheme.len() + login.len());
    uid.extend_from_slice(scheme);
    uid.extend_from_slice(login);
    Uid(uid.freeze())
}

fn reject(error: Reject) -> AppErr {
    AppErr::from(error)
}
