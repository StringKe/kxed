//! 接入节点侧 WS 代理：浏览器连接在本节点终止，握手帧与后续帧按首帧 page
//! 的 pinned tag 单跳转发到 owner，owner 产出的最终帧原样写回浏览器。

use super::channels::{ChannelReceiver, ChannelRegistration};
use super::chunks::{frames_with, PROXY_THRESHOLD};
use crate::forward::{gone_response_body, lagged_push_body, unavailable_response_body};
use crate::forward::{ForwardFailure, LcOp, LcReply, LivecellForward};
use crate::mesh::{OwnerId, MAX_MESH_PAYLOAD};
use crate::reject_app_error;
use bytes::Bytes;
use kxed_core::{AppErr, Ws};
use kxed_livecell::{ClientMessage, LivecellRuntime, Viewer};
use std::sync::Arc;

/// 代理会话入口：owner 判定由 socket.rs 给出，本模块负责握手转发、帧循环
/// 与收尾 Detach。
pub(super) async fn run(
    socket: Ws,
    runtime: Arc<LivecellRuntime>,
    forward: Arc<LivecellForward>,
    owner: OwnerId,
    viewer: Viewer,
    message: ClientMessage,
    raw: Vec<u8>,
) -> Result<(), AppErr> {
    let Some((registration, pushes)) = forward.open_channel() else {
        return Ok(());
    };
    // 代理会话的限流 key 是本机通道号：不采信任何客户端 header，也不让全节点
    // 的代理会话挤在同一个桶里。
    let channel = registration.channel();
    let Ok(admission) = forward.admit_session(channel).await else {
        return Ok(());
    };
    let reply = forward
        .ask_socket(owner, LcOp::Connect, channel, &viewer, Bytes::from(raw))
        .await;
    drop(admission);
    let echo = TrackedPage {
        page: message.page.clone(),
        revision: message.revision,
        event_id: message.event_id.clone(),
    };
    let handshake =
        match resolve(&forward, LcOp::Connect, owner, &viewer, reply, echo.clone()).await {
            Outcome::Body(body) => body,
            Outcome::Remount(body) => {
                let _ = send_body(&socket, runtime.as_ref(), &body).await;
                return Ok(());
            }
            // ask 超时或 Stream 拉取失败时 owner 可能已 attach 并起了推送泵，不能留到 ttl 才回收。
            Outcome::Close => {
                detach(&forward, owner, &registration);
                return Ok(());
            }
        };
    let mut tracked = echo;
    if let Some(next) = reply_probe(&handshake) {
        tracked.page = next.0;
        tracked.revision = next.1;
    }
    if send_body(&socket, runtime.as_ref(), &handshake)
        .await
        .is_err()
    {
        detach(&forward, owner, &registration);
        return Ok(());
    }
    let deps = ProxyDeps {
        socket,
        runtime,
        forward,
        owner,
        viewer,
        registration,
        pushes,
        tracked,
    };
    proxy_session(deps).await;
    Ok(())
}

struct ProxyDeps {
    socket: Ws,
    runtime: Arc<LivecellRuntime>,
    forward: Arc<LivecellForward>,
    owner: OwnerId,
    viewer: Viewer,
    registration: ChannelRegistration,
    pushes: ChannelReceiver,
    tracked: TrackedPage,
}

/// 合成 Remount 信号需要的回显：page 与 revision 来自回程帧，event_id 来自
/// 触发该回合的浏览器帧。三者缺一浏览器都无法让在途命令失败。
#[derive(Clone, Default)]
pub(super) struct TrackedPage {
    page: String,
    revision: u64,
    event_id: String,
}

/// 单次回程统一处置：Missing/Draining 按 §3.9 合成 Remount 帧，其余 Close。
async fn resolve(
    forward: &Arc<LivecellForward>,
    op: LcOp,
    owner: OwnerId,
    viewer: &Viewer,
    reply: Result<(LcReply, Bytes), ForwardFailure>,
    echo: TrackedPage,
) -> Outcome {
    forward.record_socket_reply(op, &reply);
    match reply {
        Ok((
            LcReply::Inline {
                http_status: 200, ..
            },
            body,
        )) => Outcome::Body(body),
        Ok((reply @ LcReply::Stream { .. }, _)) => {
            match forward.fetch_stream(owner, &reply, viewer).await {
                Ok((status, _, body)) => {
                    forward.record_ok(op);
                    if status == 200 {
                        Outcome::Body(body)
                    } else {
                        Outcome::Close
                    }
                }
                Err(failure) => {
                    forward.record_failure(op, &failure);
                    Outcome::Close
                }
            }
        }
        Ok((LcReply::Missing, _)) if forward.recovery_enabled() => Outcome::Remount(
            gone_response_body(&echo.page, echo.revision, Some(&echo.event_id)),
        ),
        Ok((LcReply::Draining, _)) if forward.recovery_enabled() => Outcome::Remount(
            unavailable_response_body(&echo.page, echo.revision, Some(&echo.event_id)),
        ),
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
        mut pushes,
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
                    if bytes.len() > MAX_MESH_PAYLOAD {
                        break;
                    }
                    if let Some(event_id) = frame_event_id(&bytes) {
                        tracked.event_id = event_id;
                    }
                    // 帧级拒绝必须是背压而不是断连：等到令牌可用再转发，等不到才收尾。
                    let Ok(admission) = forward.admit_session_wait(registration.channel()).await
                    else {
                        break;
                    };
                    if super::access::activity(&socket, &viewer).await.is_err() {
                        break;
                    }
                    let reply = forward
                        .ask_socket(
                            owner,
                            LcOp::Message,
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
            message = pushes.frames.recv() => {
                let Some(message) = message else {
                    break;
                };
                if super::access::authorize(&socket, &viewer).await.is_err() {
                    break;
                }
                if pushes.take_lagged() {
                    let lagged = lagged_push_body(&tracked.page, tracked.revision);
                    if send_body(&socket, runtime.as_ref(), &lagged).await.is_err() {
                        break;
                    }
                }
                let mut written = Ok(());
                for frame in message {
                    written = socket.send_text_wait(frame).await.map(|_| ());
                    if written.is_err() {
                        break;
                    }
                }
                if written.is_err() {
                    break;
                }
            }
            changed = membership.changed() => {
                if changed.is_err() || !forward.owner_live(owner) {
                    if forward.recovery_enabled()
                        && super::access::authorize(&socket, &viewer).await.is_ok()
                    {
                        let body =
                            gone_response_body(&tracked.page, tracked.revision, Some(&tracked.event_id));
                        let _ = send_body(&socket, runtime.as_ref(), &body).await;
                    }
                    break;
                }
            }
            _ = keepalive.tick() => {
                if super::access::authorize(&socket, &viewer).await.is_err() {
                    break;
                }
                let _ = forward.tell_socket(owner, LcOp::Message, registration.channel(), Bytes::new());
            }
        }
    }
    detach(&forward, owner, &registration);
}

/// Detach 必须是同步 tell：浏览器 Close 已让连接 terminate，包装层随时可能放弃 handler future，
/// await 上的 ask 会连着 future 一起丢弃。owner 对不存在的 attachment 空操作，ttl 回收兜底 tell 丢失。
fn detach(forward: &LivecellForward, owner: OwnerId, registration: &ChannelRegistration) {
    let _ = forward.tell_socket(owner, LcOp::Detach, registration.channel(), Bytes::new());
}

async fn deliver_reply(
    socket: &Ws,
    runtime: &LivecellRuntime,
    forward: &Arc<LivecellForward>,
    owner: OwnerId,
    viewer: &Viewer,
    reply: Result<(LcReply, Bytes), ForwardFailure>,
    tracked: &mut TrackedPage,
) -> bool {
    match resolve(
        forward,
        LcOp::Message,
        owner,
        viewer,
        reply,
        tracked.clone(),
    )
    .await
    {
        Outcome::Body(body) => {
            if let Some(next) = reply_probe(&body) {
                tracked.page = next.0;
                tracked.revision = next.1;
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

/// 与本地 send 同一约定：调用方所在回合已复查过身份，这里只写帧。
pub(super) async fn send_body(
    socket: &Ws,
    runtime: &LivecellRuntime,
    body: &[u8],
) -> Result<(), AppErr> {
    let Ok(json) = String::from_utf8(body.to_vec()) else {
        return Err(AppErr::message("Livecell proxy frame is not UTF-8"));
    };
    let frames = frames_with(PROXY_THRESHOLD, json, runtime.config().max_websocket_chunks)
        .map_err(|total| {
            AppErr::new(
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                format!("Livecell proxy response requires {total} WebSocket chunks"),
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

#[derive(serde::Deserialize)]
struct FrameProbe {
    event_id: String,
}

fn frame_event_id(bytes: &[u8]) -> Option<String> {
    serde_json::from_slice::<FrameProbe>(bytes)
        .ok()
        .map(|probe| probe.event_id)
        .filter(|event_id| !event_id.is_empty())
}

fn reply_probe(body: &[u8]) -> Option<(String, u64)> {
    serde_json::from_slice::<ReplyProbe>(body)
        .ok()
        .map(|probe| (probe.page, probe.revision))
}
