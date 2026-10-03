use super::{
    as_viewer,
    forward::{expired_response_body, gone_response_body, LivecellForward},
    guard_viewer,
    placement::Locality,
    runtime_app_error, CommandTasks,
};
use kxed_core::{AppErr, Ws, WsFrame};
use kxed_livecell::{
    ClientKind, ClientMessage, ConnectOutcome, ConnectedPage, Effect, LivecellLimits,
    LivecellRuntime, RuntimeError, ServerMessage, Viewer,
};
use std::ops::ControlFlow;
use std::sync::{Arc, OnceLock};

mod absence;
mod access;
mod channels;
mod chunks;
mod lease;
mod proxy;
mod rejection;

pub(crate) use channels::{ChannelReceiver, ChannelRegistration, LivecellChannels};
pub(crate) use chunks::{frames_with, PROXY_THRESHOLD};
pub(crate) use rejection::{Echo, Echoed};

/// build 期注册、start 期填充的槽位：WS 路由必须在 build 期挂上，而 LivecellForward
/// 与 plugin task group 到 start 期才存在。转发器为空即 N=1、forward 关闭或 `auto` 尚未激活。
pub(crate) struct ForwardSlot {
    forward: OnceLock<Arc<LivecellForward>>,
    commands: CommandTasks,
}

impl ForwardSlot {
    pub(super) fn new() -> Self {
        Self {
            forward: OnceLock::new(),
            commands: CommandTasks::default(),
        }
    }

    pub(super) fn set(&self, forward: Arc<LivecellForward>) {
        let _ = self.forward.set(forward);
    }

    pub(super) fn install_commands(&self, tasks: kxed_core::plugin::PluginTasks) {
        self.commands.install(tasks);
    }

    #[cfg(test)]
    pub(crate) fn commands(&self) -> &CommandTasks {
        &self.commands
    }

    pub(crate) fn get(&self) -> Option<Arc<LivecellForward>> {
        self.forward.get().cloned()
    }
}

pub(super) async fn websocket(
    mut socket: Ws,
    runtime: Arc<LivecellRuntime>,
    forward_slot: Arc<ForwardSlot>,
) -> Result<(), AppErr> {
    let Some(frame) = socket.recv().await? else {
        return Ok(());
    };
    let raw = frame_bytes(frame);
    let message = decode_frame_bytes(runtime.as_ref(), &raw)?;
    // 连接的 viewer 由首帧回显的页面 guard 决定，之后各帧都按这个 viewer 比对页面；
    // 认证存储不可用时与 access 的 503 一样按断线处理，浏览器退避重连。
    let viewer = guard_viewer(socket.request_context(), message.guard.as_deref())?;
    let echo = Echo::new(&message.page, message.revision, &message.event_id);
    access::authorize(&socket, runtime.as_ref(), &viewer, echo).await?;
    let scope = viewer.clone();
    let commands = forward_slot.commands.clone();
    as_viewer(&scope, async move {
        let Some(forward) = forward_slot.get() else {
            return local_websocket(socket, runtime, &commands, viewer, message).await;
        };
        match forward.locate(&message.page) {
            Locality::Foreign(owner) => {
                proxy::run(socket, runtime, forward, owner, viewer, message, raw).await
            }
            // recovery 开启时本机未命中的死 page 转成一条可回显的 Remount 帧：
            // 发完即正常关闭，浏览器带表单态原地重挂。
            Locality::Gone if forward.recovery_enabled() => {
                let body =
                    gone_response_body(&message.page, message.revision, Some(&message.event_id));
                chunks::send_body(&socket, runtime.as_ref(), &body)
                    .await
                    .map(drop)
            }
            // 放置视图尚未验证到可以宣告缺席：直接关闭，浏览器按退避重连。
            Locality::Unsettled => Ok(()),
            _ => local_websocket(socket, runtime, &commands, viewer, message).await,
        }
    })
    .await
}

/// 本地路径：与 forward 引入前完全一致；死 page 按 recovery 开关回 Remount 或 page_gone。
async fn local_websocket(
    socket: Ws,
    runtime: Arc<LivecellRuntime>,
    commands: &CommandTasks,
    viewer: Viewer,
    message: ClientMessage,
) -> Result<(), AppErr> {
    // recovery 开启后死 page 的 connect 会拿到一条合成 Remount 帧，关闭时回 page_gone；
    // 两者都发完即正常关闭，后者让浏览器停止对死 page 的无限重连。
    let (page, revision, event_id) = (
        message.page.clone(),
        message.revision,
        message.event_id.clone(),
    );
    let ack = kxed_livecell::command_ack_requested(&message);
    let outcome = match runtime.connect(message, &viewer).await {
        Err(RuntimeError::PageNotFound) => {
            let body = expired_response_body(&page, revision, &event_id);
            return chunks::send_body(&socket, runtime.as_ref(), &body)
                .await
                .map(drop);
        }
        // revision 分叉回一条冲突回执：裸关闭只会让浏览器带着同一个旧 revision 反复重连。
        Err(error) => {
            let echo = Echo::new(&page, revision, &event_id);
            let Some(body) = echo.rejection(ClientKind::Connect, &error) else {
                return Err(runtime_app_error(error));
            };
            return chunks::send_body(&socket, runtime.as_ref(), &body)
                .await
                .map(drop);
        }
        Ok(outcome) => outcome,
    };
    let connected = match outcome {
        ConnectOutcome::Remount(signal) => {
            return send(&socket, runtime.as_ref(), &signal).await.map(drop);
        }
        ConnectOutcome::Attached(connected) => connected,
        _ => return Ok(()),
    };
    let mut lease = ConnectionLease {
        runtime: runtime.clone(),
        session: connected.session.clone(),
        page: connected.page.clone(),
    };
    connected_loop(
        socket, runtime, commands, viewer, connected, &mut lease, ack,
    )
    .await
}

struct ConnectionLease {
    runtime: Arc<LivecellRuntime>,
    session: String,
    page: String,
}

impl Drop for ConnectionLease {
    fn drop(&mut self) {
        self.runtime.disconnect(&self.session, &self.page);
    }
}

async fn connected_loop(
    mut socket: Ws,
    runtime: Arc<LivecellRuntime>,
    commands: &CommandTasks,
    viewer: Viewer,
    connected: ConnectedPage,
    lease: &mut ConnectionLease,
    ack: bool,
) -> Result<(), AppErr> {
    let mut page = connected.page;
    let session = connected.session;
    let mut receiver = connected.receiver;
    // 认证失效回执回显的是最近一条出站帧的 revision 与最近一条入站命令的 event_id。
    let mut revision = connected.response.revision;
    let mut event_id = connected.response.event_id.clone().unwrap_or_default();
    if send(&socket, runtime.as_ref(), &connected.response)
        .await?
        .is_break()
    {
        return Ok(());
    }
    // 本地连接的可达性由 socket 自身证明：不周期刷新 connection_seen，engine 会
    // 按「远端连接失联」的规则把一条完全健康的空闲连接连同 page 一起回收。
    // 下限只防止极小 ttl 把刷新变成热循环，必须始终短于它保护的 connection_ttl。
    let period = (runtime.config().connection_ttl / 3).max(std::time::Duration::from_millis(10));
    let mut keepalive = tokio::time::interval(period);
    keepalive.tick().await;
    let mut push_gate = access::PushGate::default();
    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                let echo = Echo::new(&page, revision, &event_id);
                access::authorize(&socket, runtime.as_ref(), &viewer, echo).await?;
                push_gate.mark();
                runtime
                    .touch_connection(&session, &page)
                    .map_err(runtime_app_error)?;
            }
            frame = socket.recv() => {
                let Some(frame) = frame? else {
                    return Ok(());
                };
                let bytes = frame_bytes(frame);
                if let Some(answered) = chunks::answer_probe(&socket, &bytes).await {
                    if answered?.is_break() {
                        return Ok(());
                    }
                    continue;
                }
                let message = decode_frame_bytes(runtime.as_ref(), &bytes)?;
                if ack && chunks::send_ack(&socket, &message.event_id).await?.is_break() {
                    return Ok(());
                }
                event_id.clone_from(&message.event_id);
                let echo = Echo::new(&page, revision, &event_id);
                access::activity(&socket, runtime.as_ref(), &viewer, echo).await?;
                runtime
                    .touch_connection(&session, &page)
                    .map_err(runtime_app_error)?;
                let kind = message.kind;
                let response = match crate::handle_detached(runtime.as_ref(), commands, message, &viewer).await {
                    Ok(response) => response,
                    Err(error) => match echo.rejection(kind, &error) {
                        Some(body) => {
                            if chunks::send_body(&socket, runtime.as_ref(), &body).await?.is_break() {
                                return Ok(());
                            }
                            continue;
                        }
                        None => return Err(runtime_app_error(error)),
                    },
                };
                revision = response.revision;
                if response.page != page {
                    runtime
                        .transfer_connection(&session, &page, &response.page)
                        .map_err(runtime_app_error)?;
                    lease.page.clone_from(&response.page);
                }
                page = response.page.clone();
                if send(&socket, runtime.as_ref(), &response).await?.is_break() {
                    return Ok(());
                }
            }
            push = receiver.recv() => match push {
                Ok(push) if !push.applies_to(&page) => {}
                Ok(push) if !push.is_lagged() => {
                    let echo = Echo::new(&page, revision, &event_id);
                    access::authorize_push(&socket, runtime.as_ref(), &viewer, echo, &mut push_gate).await?;
                    runtime
                        .touch_connection(&session, &page)
                        .map_err(runtime_app_error)?;
                    let response = runtime
                        .push_response(&session, &page, &viewer, &push)
                        .await
                        .map_err(runtime_app_error)?;
                    revision = response.revision;
                    if send(&socket, runtime.as_ref(), &response).await?.is_break() {
                        return Ok(());
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let echo = Echo::new(&page, revision, &event_id);
                    access::authorize_push(&socket, runtime.as_ref(), &viewer, echo, &mut push_gate).await?;
                    let response = runtime
                        .effect_response(&session, &page, &viewer, Effect::Event {
                        name: "livecell:realtime-lagged".to_string(),
                        payload: serde_json::json!({}),
                        })
                        .await
                        .map_err(runtime_app_error)?;
                    revision = response.revision;
                    if send(&socket, runtime.as_ref(), &response).await?.is_break() {
                        return Ok(());
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
            }
        }
    }
}

/// 只写帧不复查身份：每条出站帧所在回合已先做过一次 authorize 或 activity，
/// 再查一次会让每帧的认证存储往返翻倍。
async fn send(
    socket: &Ws,
    runtime: &LivecellRuntime,
    response: &ServerMessage,
) -> Result<ControlFlow<()>, AppErr> {
    let json = String::from_utf8(
        runtime
            .encode_response(response)
            .map_err(super::runtime_app_error)?,
    )
    .map_err(|error| {
        AppErr::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            error.to_string(),
        )
    })?;
    let frames = chunks::frames(json, runtime.config().max_websocket_chunks).map_err(|total| {
        AppErr::new(
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            format!("Livecell response requires {total} WebSocket chunks"),
        )
    })?;
    chunks::write_frames(socket, frames).await
}

pub(super) fn frame_bytes(frame: WsFrame) -> Vec<u8> {
    match frame {
        WsFrame::Text(text) => text.as_bytes().to_vec(),
        WsFrame::Binary(bytes) => bytes.to_vec(),
    }
}

fn decode_frame_bytes(runtime: &LivecellRuntime, bytes: &[u8]) -> Result<ClientMessage, AppErr> {
    runtime
        .decode_message(bytes)
        .map_err(|error| AppErr::new(axum::http::StatusCode::BAD_REQUEST, error.to_string()))
}

/// 上传 handler 与 cleanup 各占至多 max_inflight_uploads 个 plugin task；plugin task group
/// 共 1024 个名额，两者合计不超过一半，命令始终有名额可用。
const MAX_INFLIGHT_UPLOADS: usize = 256;

pub(super) fn validate_limits(config: LivecellLimits) -> kxed_core::plugin::PluginResult {
    if config.max_inflight_uploads > MAX_INFLIGHT_UPLOADS {
        return Err(format!(
            "Livecell max_inflight_uploads must not exceed {MAX_INFLIGHT_UPLOADS}"
        )
        .into());
    }
    let capacity = chunks::capacity(config.max_websocket_chunks);
    if config.max_response_bytes > capacity {
        return Err(format!(
            "Livecell max_response_bytes must not exceed the configured WebSocket chunk capacity {capacity}"
        )
        .into());
    }
    Ok(())
}
