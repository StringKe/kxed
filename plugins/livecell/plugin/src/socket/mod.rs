use super::{
    as_viewer,
    forward::{expired_response_body, gone_response_body, LivecellForward},
    guard_viewer,
    placement::Locality,
    runtime_app_error,
};
use kxed_core::{AppErr, Ws, WsFrame};
use kxed_livecell::{
    ClientMessage, ConnectOutcome, ConnectedPage, Effect, LivecellLimits, LivecellRuntime,
    RuntimeError, ServerMessage, Viewer,
};
use std::sync::{Arc, OnceLock};

mod access;
mod channels;
mod chunks;
mod proxy;

pub(crate) use channels::{ChannelReceiver, ChannelRegistration, LivecellChannels};
pub(crate) use chunks::{frames_with, PROXY_THRESHOLD};

/// build 期注册、start 期填充的转发器槽位：WS 路由必须在 build 期挂上，
/// 而 LivecellForward 到 start 期才存在。槽位恒空即 N=1 / forward 关闭，
/// WS 处理与今天逐字节一致。
pub(super) struct ForwardSlot(OnceLock<Arc<LivecellForward>>);

impl ForwardSlot {
    pub(super) fn new() -> Self {
        Self(OnceLock::new())
    }

    pub(super) fn set(&self, forward: Arc<LivecellForward>) {
        let _ = self.0.set(forward);
    }

    fn get(&self) -> Option<Arc<LivecellForward>> {
        self.0.get().cloned()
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
    // 连接的 viewer 由首帧回显的页面 guard 决定，之后各帧都按这个 viewer 比对页面。
    let viewer = guard_viewer(socket.request_context(), message.guard.as_deref());
    access::authorize(&socket, &viewer).await?;
    let scope = viewer.clone();
    as_viewer(&scope, async move {
        let Some(forward) = forward_slot.get() else {
            return local_websocket(socket, runtime, viewer, message).await;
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
                chunks::send_body(&socket, runtime.as_ref(), &body).await?;
                Ok(())
            }
            // 放置视图尚未验证到可以宣告缺席：直接关闭，浏览器按退避重连。
            Locality::Unsettled => Ok(()),
            _ => local_websocket(socket, runtime, viewer, message).await,
        }
    })
    .await
}

/// 本地路径：与 forward 引入前完全一致；死 page 按 recovery 开关回 Remount 或 page_gone。
async fn local_websocket(
    socket: Ws,
    runtime: Arc<LivecellRuntime>,
    viewer: Viewer,
    message: ClientMessage,
) -> Result<(), AppErr> {
    // recovery 开启后死 page 的 connect 会拿到一条合成 Remount 帧，关闭时回 page_gone；
    // 两者都发完即正常关闭，后者让浏览器停止对死 page 的无限重连。
    let echo = (
        message.page.clone(),
        message.revision,
        message.event_id.clone(),
    );
    let outcome = match runtime.connect(message, &viewer).await {
        Err(RuntimeError::PageNotFound) => {
            let body = expired_response_body(&echo.0, echo.1, &echo.2);
            return chunks::send_body(&socket, runtime.as_ref(), &body).await;
        }
        outcome => outcome.map_err(runtime_app_error)?,
    };
    let connected = match outcome {
        ConnectOutcome::Remount(signal) => {
            send(&socket, runtime.as_ref(), &signal).await?;
            return Ok(());
        }
        ConnectOutcome::Attached(connected) => connected,
        _ => return Ok(()),
    };
    let mut lease = ConnectionLease {
        runtime: runtime.clone(),
        session: connected.session.clone(),
        page: connected.page.clone(),
    };
    connected_loop(socket, runtime, viewer, connected, &mut lease).await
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
    viewer: Viewer,
    connected: ConnectedPage,
    lease: &mut ConnectionLease,
) -> Result<(), AppErr> {
    let mut page = connected.page;
    let session = connected.session;
    let mut receiver = connected.receiver;
    send(&socket, runtime.as_ref(), &connected.response).await?;
    // 本地连接的可达性由 socket 自身证明：不周期刷新 connection_seen，engine 会
    // 按「远端连接失联」的规则把一条完全健康的空闲连接连同 page 一起回收。
    // 下限只防止极小 ttl 把刷新变成热循环，必须始终短于它保护的 connection_ttl。
    let period = (runtime.config().connection_ttl / 3).max(std::time::Duration::from_millis(10));
    let mut keepalive = tokio::time::interval(period);
    keepalive.tick().await;
    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                access::authorize(&socket, &viewer).await?;
                runtime
                    .touch_connection(&session, &page)
                    .map_err(runtime_app_error)?;
            }
            frame = socket.recv() => {
                let Some(frame) = frame? else {
                    return Ok(());
                };
                access::activity(&socket, &viewer).await?;
                runtime
                    .touch_connection(&session, &page)
                    .map_err(runtime_app_error)?;
                let response = runtime
                    .handle(decode_frame(runtime.as_ref(), frame)?, &viewer)
                    .await
                    .map_err(runtime_app_error)?;
                if response.page != page {
                    runtime
                        .transfer_connection(&session, &page, &response.page)
                        .map_err(runtime_app_error)?;
                    lease.page.clone_from(&response.page);
                }
                page = response.page.clone();
                send(&socket, runtime.as_ref(), &response).await?;
            }
            push = receiver.recv() => match push {
                Ok(push) if push.applies_to(&page) => {
                    access::authorize(&socket, &viewer).await?;
                    runtime
                        .touch_connection(&session, &page)
                        .map_err(runtime_app_error)?;
                    let response = runtime
                        .push_response(&session, &page, &viewer, &push)
                        .await
                        .map_err(runtime_app_error)?;
                    send(&socket, runtime.as_ref(), &response).await?;
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    access::authorize(&socket, &viewer).await?;
                    let response = runtime
                        .effect_response(&session, &page, &viewer, Effect::Event {
                        name: "livecell:realtime-lagged".to_string(),
                        payload: serde_json::json!({}),
                        })
                        .await
                        .map_err(runtime_app_error)?;
                    send(&socket, runtime.as_ref(), &response).await?;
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
) -> Result<(), AppErr> {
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
    for frame in frames {
        socket
            .send_text_wait(frame)
            .await
            .map_err(super::reject_app_error)?;
    }
    Ok(())
}

pub(super) fn frame_bytes(frame: WsFrame) -> Vec<u8> {
    match frame {
        WsFrame::Text(text) => text.as_bytes().to_vec(),
        WsFrame::Binary(bytes) => bytes.to_vec(),
    }
}

fn decode_frame(runtime: &LivecellRuntime, frame: WsFrame) -> Result<ClientMessage, AppErr> {
    decode_frame_bytes(runtime, &frame_bytes(frame))
}

fn decode_frame_bytes(runtime: &LivecellRuntime, bytes: &[u8]) -> Result<ClientMessage, AppErr> {
    runtime
        .decode_message(bytes)
        .map_err(|error| AppErr::new(axum::http::StatusCode::BAD_REQUEST, error.to_string()))
}

pub(super) fn validate_limits(config: LivecellLimits) -> kxed_core::plugin::PluginResult {
    let capacity = chunks::capacity(config.max_websocket_chunks);
    if config.max_response_bytes > capacity {
        return Err(format!(
            "Livecell max_response_bytes must not exceed the configured WebSocket chunk capacity {capacity}"
        )
        .into());
    }
    Ok(())
}
