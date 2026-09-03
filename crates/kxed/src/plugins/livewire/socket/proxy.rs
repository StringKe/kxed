//! 接入节点侧 WS 代理：浏览器连接在本节点终止，握手帧与后续帧按首帧 page
//! 的 pinned tag 单跳转发到 owner，owner 产出的最终帧原样写回浏览器。

use super::chunks::{frames_with, PROXY_THRESHOLD};
use crate::plugins::livewire::forward::{gone_response_body, unavailable_response_body};
use crate::plugins::livewire::forward::{ForwardFailure, LivewireForward, LwOp, LwReply};
use crate::plugins::livewire::reject_app_error;
use crate::{AppErr, Ws};
use bytes::Bytes;
use kxed_fabric::{NodeId, MAX_PAYLOAD};
use kxed_livewire::{ClientMessage, LivewireRuntime, Viewer};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// 回推通道的排队深度：socket 写停滞时拒收新帧而非无界堆积。
const CHANNEL_BUFFER: usize = 32;

/// 接入节点的 WS 通道登记表：通道号从 1 开始，0 表示无回推通道。
pub(crate) struct LivewireChannels {
    inner: Mutex<ChannelsInner>,
    max_channels: usize,
}

struct ChannelsInner {
    next: u64,
    map: HashMap<u64, mpsc::Sender<String>>,
}

pub(crate) struct ChannelRegistration {
    channel: u64,
    channels: Arc<LivewireChannels>,
}

impl ChannelRegistration {
    pub(crate) fn channel(&self) -> u64 {
        self.channel
    }
}

impl Drop for ChannelRegistration {
    fn drop(&mut self) {
        self.channels
            .inner
            .lock()
            .expect("Livewire channels")
            .map
            .remove(&self.channel);
    }
}

pub(crate) struct ChannelFull;

impl LivewireChannels {
    pub(crate) fn new(max_channels: usize) -> Self {
        Self {
            inner: Mutex::new(ChannelsInner {
                next: 0,
                map: HashMap::new(),
            }),
            max_channels,
        }
    }

    pub(crate) fn register(
        self: &Arc<Self>,
    ) -> Result<(ChannelRegistration, mpsc::Receiver<String>), ChannelFull> {
        let mut guard = self.inner.lock().expect("Livewire channels");
        if guard.map.len() >= self.max_channels {
            return Err(ChannelFull);
        }
        let mut channel = guard.next.wrapping_add(1).max(1);
        while guard.map.contains_key(&channel) {
            channel = channel.wrapping_add(1).max(1);
        }
        let (tx, rx) = mpsc::channel(CHANNEL_BUFFER);
        guard.map.insert(channel, tx);
        guard.next = channel;
        Ok((
            ChannelRegistration {
                channel,
                channels: self.clone(),
            },
            rx,
        ))
    }

    /// owner 推送泵回推的帧投递到对应通道；通道已注销或排队满即丢弃，
    /// 语义同本地 broadcast lagging，浏览器靠重连与去重环恢复。
    pub(crate) fn deliver(&self, channel: u64, frame: String) {
        let guard = self.inner.lock().expect("Livewire channels");
        if let Some(tx) = guard.map.get(&channel) {
            let _ = tx.try_send(frame);
        }
    }
}

/// 代理会话入口：owner 判定由 socket.rs 给出，本模块负责握手转发、帧循环
/// 与收尾 Detach。
pub(super) async fn run(
    socket: Ws,
    runtime: Arc<LivewireRuntime>,
    forward: Arc<LivewireForward>,
    owner: NodeId,
    viewer: Viewer,
    message: ClientMessage,
    raw: Vec<u8>,
) -> Result<(), AppErr> {
    let Ok((registration, push_rx)) = forward.channels().register() else {
        return Ok(());
    };
    let Ok(admission) = forward.admit(None).await else {
        return Ok(());
    };
    let reply = forward
        .ask_socket(
            owner,
            LwOp::Connect,
            registration.channel(),
            &viewer,
            Bytes::from(raw),
        )
        .await;
    drop(admission);
    let echo = (message.page.clone(), message.revision);
    let handshake = match resolve(&forward, owner, &viewer, reply, echo).await {
        Outcome::Body(body) => body,
        Outcome::Remount(body) => {
            let _ = send_body(&socket, runtime.as_ref(), &body).await;
            return Ok(());
        }
        Outcome::Close => return Ok(()),
    };
    let tracked = reply_probe(&handshake).unwrap_or((message.page.clone(), message.revision));
    if send_body(&socket, runtime.as_ref(), &handshake)
        .await
        .is_err()
    {
        // Detach 必须是同步 tell：浏览器 Close 已让连接 terminate，包装层随时
        // 可能放弃 handler future，await 上的 ask 会被连着 future 一起丢弃；
        // owner 侧 ttl 回收是 tell 丢失时的兜底。
        let _ = forward.tell_socket(owner, LwOp::Detach, registration.channel(), Bytes::new());
        return Ok(());
    }
    let deps = ProxyDeps {
        socket,
        runtime,
        forward,
        owner,
        viewer,
        registration,
        push_rx,
        tracked,
    };
    proxy_session(deps).await;
    Ok(())
}

struct ProxyDeps {
    socket: Ws,
    runtime: Arc<LivewireRuntime>,
    forward: Arc<LivewireForward>,
    owner: NodeId,
    viewer: Viewer,
    registration: ChannelRegistration,
    push_rx: mpsc::Receiver<String>,
    tracked: (String, u64),
}

/// 单次回程统一处置：Missing/Draining 按 §3.9 合成 Remount 帧，其余 Close。
async fn resolve(
    forward: &Arc<LivewireForward>,
    owner: NodeId,
    viewer: &Viewer,
    reply: Result<(LwReply, Bytes), ForwardFailure>,
    echo: (String, u64),
) -> Outcome {
    match reply {
        Ok((
            LwReply::Inline {
                http_status: 200, ..
            },
            body,
        )) => Outcome::Body(body),
        Ok((reply @ LwReply::Stream { .. }, _)) => {
            match forward.fetch_stream(owner, &reply, viewer).await {
                Ok((200, _, body)) => Outcome::Body(body),
                _ => Outcome::Close,
            }
        }
        Ok((LwReply::Missing, _)) if forward.recovery_enabled() => {
            Outcome::Remount(gone_response_body(&echo.0, echo.1))
        }
        Ok((LwReply::Draining, _)) if forward.recovery_enabled() => {
            Outcome::Remount(unavailable_response_body(&echo.0, echo.1))
        }
        _ => Outcome::Close,
    }
}

enum Outcome {
    Body(Bytes),
    Remount(Bytes),
    Close,
}

/// 帧循环。所有错误路径都以 break 收尾：连接已不可用，唯一正确的动作是走
/// Detach 清理 owner 侧 attachment，浏览器按既有退避策略重连。
async fn proxy_session(deps: ProxyDeps) {
    let ProxyDeps {
        mut socket,
        runtime,
        forward,
        owner,
        viewer,
        registration,
        mut push_rx,
        mut tracked,
    } = deps;
    let mut membership = forward.subscribe_membership();
    let mut keepalive = tokio::time::interval(forward.connection_ttl() / 3);
    keepalive.tick().await;
    loop {
        tokio::select! {
            frame = socket.recv() => match frame {
                Ok(Some(frame)) => {
                    let bytes = super::frame_bytes(frame);
                    if bytes.len() > MAX_PAYLOAD {
                        break;
                    }
                    let Ok(admission) = forward.admit(None).await else {
                        break;
                    };
                    let reply = forward
                        .ask_socket(
                            owner,
                            LwOp::Message,
                            registration.channel(),
                            &viewer,
                            Bytes::from(bytes),
                        )
                        .await;
                    drop(admission);
                    if !deliver_reply(
                        &socket,
                        runtime.as_ref(),
                        &forward,
                        owner,
                        &viewer,
                        reply,
                        &mut tracked,
                    )
                    .await
                    {
                        break;
                    }
                }
                Ok(None) | Err(_) => break,
            },
            frame = push_rx.recv() => {
                let Some(frame) = frame else {
                    break;
                };
                if socket.send_text_wait(frame).await.is_err() {
                    break;
                }
            }
            changed = membership.changed() => {
                if changed.is_err() || !forward.node_live(owner) {
                    if forward.recovery_enabled() {
                        let body = gone_response_body(&tracked.0, tracked.1);
                        let _ = send_body(&socket, runtime.as_ref(), &body).await;
                    }
                    break;
                }
            }
            _ = keepalive.tick() => {
                let _ = forward.tell_socket(owner, LwOp::Message, registration.channel(), Bytes::new());
            }
        }
    }
    // Detach 必须是同步 tell：浏览器 Close 已让连接 terminate，包装层随时
    // 可能放弃 handler future，await 上的 ask 会被连着 future 一起丢弃；
    // owner 侧 ttl 回收是 tell 丢失时的兜底。
    let _ = forward.tell_socket(owner, LwOp::Detach, registration.channel(), Bytes::new());
}

async fn deliver_reply(
    socket: &Ws,
    runtime: &LivewireRuntime,
    forward: &Arc<LivewireForward>,
    owner: NodeId,
    viewer: &Viewer,
    reply: Result<(LwReply, Bytes), ForwardFailure>,
    tracked: &mut (String, u64),
) -> bool {
    let echo = (tracked.0.clone(), tracked.1);
    match resolve(forward, owner, viewer, reply, echo).await {
        Outcome::Body(body) => {
            if let Some(next) = reply_probe(&body) {
                *tracked = next;
            }
            send_body(socket, runtime, &body).await.is_ok()
        }
        Outcome::Remount(body) => {
            let _ = send_body(socket, runtime, &body).await;
            false
        }
        Outcome::Close => false,
    }
}

pub(super) async fn send_body(
    socket: &Ws,
    runtime: &LivewireRuntime,
    body: &[u8],
) -> Result<(), AppErr> {
    let Ok(json) = String::from_utf8(body.to_vec()) else {
        return Err(AppErr::message("Livewire proxy frame is not UTF-8"));
    };
    let frames = frames_with(PROXY_THRESHOLD, json, runtime.config().max_websocket_chunks)
        .map_err(|total| {
            AppErr::new(
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                format!("Livewire proxy response requires {total} WebSocket chunks"),
            )
        })?;
    for frame in frames {
        socket
            .send_text_wait(frame)
            .await
            .map_err(reject_app_error)?;
    }
    Ok(())
}

/// 回程帧携带的 page 与 revision 是接入节点合成 Remount 信号时的回显来源：
/// navigate 换页由 owner 在代理内部完成，接入节点只能从回程帧学习当前值。
#[derive(serde::Deserialize)]
struct ReplyProbe {
    page: String,
    revision: u64,
}

fn reply_probe(body: &[u8]) -> Option<(String, u64)> {
    serde_json::from_slice::<ReplyProbe>(body)
        .ok()
        .map(|probe| (probe.page, probe.revision))
}
