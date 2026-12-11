//! 接入节点侧 WS 代理：浏览器连接在本节点终止，握手帧与后续帧按首帧 page 的 pinned tag 单跳转发到 owner，owner 产出的最终帧原样写回浏览器。

mod peek;
mod signal;
#[cfg(test)]
mod tests;

use super::absence::OwnerAbsence;
use super::access::Access;
use super::channels::ChannelReceiver;
use super::chunks::{answer_probe, delivered, send_ack, send_body};
use super::lease::{handshake, AttachLease};
use crate::livecell::forward::leave_hold;
use crate::livecell::forward::{
    expired_response_body, gone_response_body, lagged_push_body, unavailable_response_body,
};
use crate::livecell::forward::{ForwardFailure, LcOp, LcReply, LivecellForward};
use crate::livecell::mesh::{OwnerId, MAX_MESH_PAYLOAD};
use bytes::Bytes;
use kxed_core::{AppErr, Ws};
use kxed_livecell::{is_command_ack_requested, ClientMessage, LivecellRuntime, Viewer};
use peek::{frame_event_id, is_connect_frame, reply_probe};
use signal::{owner_gone, owner_vacated};
use std::sync::Arc;
use tokio::time::Instant;

/// 代理会话入口：owner 判定由 socket.rs 给出，本模块负责握手转发与帧循环，收尾 Detach 由 AttachLease 在任何退出路径上发出。
pub(super) async fn run(
    socket: Ws,
    runtime: Arc<LivecellRuntime>,
    forward: Arc<LivecellForward>,
    owner: OwnerId,
    viewer: Viewer,
    message: ClientMessage,
    raw: Vec<u8>,
) -> Result<(), AppErr> {
    let Some((lease, pushes, reply)) = handshake(&forward, owner, &viewer, raw).await else {
        return Ok(());
    };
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
            Outcome::Close => return Ok(()),
        };
    let mut tracked = echo;
    if let Some(next) = reply_probe(&handshake) {
        tracked.page = next.0;
        tracked.revision = next.1;
    }
    if !delivered(send_body(&socket, runtime.as_ref(), &handshake).await) {
        return Ok(());
    }
    let deps = ProxyDeps {
        socket,
        runtime,
        forward,
        owner,
        viewer,
        lease,
        pushes,
        tracked,
        ack: is_command_ack_requested(&message),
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
    lease: AttachLease,
    pushes: ChannelReceiver,
    tracked: TrackedPage,
    ack: bool,
}

/// 合成 Remount 信号需要的回显：page 与 revision 来自回程帧，event_id 来自触发该回合的浏览器帧。三者缺一浏览器都无法让在途命令失败。
#[derive(Clone, Default)]
pub(super) struct TrackedPage {
    page: String,
    revision: u64,
    event_id: String,
}

impl TrackedPage {
    fn echo(&self) -> super::Echo<'_> {
        super::Echo::new(&self.page, self.revision, &self.event_id)
    }
}

/// 单次回程统一处置：Missing/Draining（含 owner 已停止收发的 Closed）按 plugins/livecell/engine/docs/LIVECELL.md 第 8.3 节合成 Remount 帧，recovery 关闭时 Missing 回 page_gone，其余 Close。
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
        Ok((LcReply::Missing, _)) if forward.is_recovery_enabled() => Outcome::Remount(
            gone_response_body(&echo.page, echo.revision, Some(&echo.event_id)),
        ),
        Ok((LcReply::Draining, _)) if forward.is_recovery_enabled() => Outcome::Remount(
            unavailable_response_body(&echo.page, echo.revision, Some(&echo.event_id)),
        ),
        Err(failure) if failure.owner_stopped() && forward.is_recovery_enabled() => {
            Outcome::Remount(unavailable_response_body(
                &echo.page,
                echo.revision,
                Some(&echo.event_id),
            ))
        }
        Ok((LcReply::Missing, _)) => Outcome::Remount(expired_response_body(
            &echo.page,
            echo.revision,
            &echo.event_id,
        )),
        _ => Outcome::Close,
    }
}

enum Outcome {
    Body(Bytes),
    Remount(Bytes),
    Close,
}

/// 帧循环。所有错误路径都以 break 收尾：连接已不可用，lease 随之 Detach 清理 owner 侧 attachment，浏览器按断线退避策略重连。
async fn proxy_session(deps: ProxyDeps) {
    let ProxyDeps {
        mut socket,
        runtime,
        forward,
        owner,
        viewer,
        lease,
        mut pushes,
        mut tracked,
        ack,
    } = deps;
    let mut access = Access::new(&socket, &viewer);
    let mut membership = forward.subscribe_membership();
    let ttl = forward.connection_idle_timeout();
    let mut absence = OwnerAbsence::new(leave_hold(ttl), ttl);
    // 握手期间 owner 可能已离开视图：此后不再有成员变化时，只能靠这一次观察起算离开保持期。
    absence.observe(forward.owner_live(owner), Instant::now());
    let mut keepalive = tokio::time::interval(ttl / 3);
    keepalive.tick().await;
    let mut vacated = false;
    loop {
        tokio::select! {
            frame = socket.recv() => match frame {
                Ok(Some(frame)) => {
                    let bytes = super::frame_bytes(frame);
                    if bytes.len() > MAX_MESH_PAYLOAD {
                        break;
                    }
                    if let Some(answered) = answer_probe(&socket, &bytes).await {
                        if delivered(answered) {
                            continue;
                        }
                        break;
                    }
                    if is_connect_frame(&bytes) {
                        break;
                    }
                    if let Some(event_id) = frame_event_id(&bytes) {
                        if ack && !delivered(send_ack(&socket, &event_id).await) {
                            break;
                        }
                        tracked.event_id = event_id;
                    }
                    if vacated {
                        owner_vacated(&socket, &mut access, &runtime, &tracked, true).await;
                        break;
                    }
                    // 帧级拒绝必须是背压而不是断连：等到令牌可用再转发，等不到才收尾。
                    let Ok(admission) = forward.admit_session_wait(lease.channel()).await
                    else {
                        break;
                    };
                    if access.activity(&socket, &runtime, tracked.echo()).await.is_err() {
                        break;
                    }
                    let reply = forward
                        .ask_socket(
                            owner,
                            LcOp::Message,
                            lease.channel(),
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
                if access.authorize(&socket, &runtime, tracked.echo()).await.is_err() {
                    break;
                }
                if pushes.take_lagged() && !send_lagged(&socket, &runtime, &tracked).await {
                    break;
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
            // 丢掉的是最后一条推送时不会再有下一条消息替它带出 lagged，这里立即补发。
            () = pushes.lagging.notified() => {
                if !pushes.take_lagged() {
                    continue;
                }
                if access.authorize(&socket, &runtime, tracked.echo()).await.is_err()
                    || !send_lagged(&socket, &runtime, &tracked).await
                {
                    break;
                }
            }
            changed = membership.changed() => {
                if changed.is_err() {
                    owner_gone(&socket, &mut access, &runtime, &forward, &tracked).await;
                    break;
                }
                absence.observe(forward.owner_live(owner), Instant::now());
            }
            () = absence.elapsed() => {
                owner_gone(&socket, &mut access, &runtime, &forward, &tracked).await;
                break;
            }
            _ = keepalive.tick(), if !vacated => {
                if access.authorize(&socket, &runtime, tracked.echo()).await.is_err() {
                    break;
                }
                let sent = forward.tell_socket(owner, LcOp::Message, lease.channel(), Bytes::new());
                absence.observe_delivery(sent.is_ok(), Instant::now());
            }
            // owner 已摘除 attachment（离开保持期满、ttl 耗尽或 drain）：recovery 开启时推一条 unavailable 重挂信号并保持连接，之后的帧不再转发、同样回 unavailable（plugins/livecell/engine/docs/LIVECELL.md 第 8.3 节）；关闭时断开，由浏览器重连。
            _ = pushes.vacated.notified(), if !vacated => {
                if !forward.is_recovery_enabled() {
                    break;
                }
                vacated = true;
                owner_vacated(&socket, &mut access, &runtime, &tracked, false).await;
            }
        }
    }
}

async fn send_lagged(socket: &Ws, runtime: &Arc<LivecellRuntime>, tracked: &TrackedPage) -> bool {
    let lagged = lagged_push_body(&tracked.page, tracked.revision, &tracked.event_id);
    delivered(send_body(socket, runtime.as_ref(), &lagged).await)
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
            delivered(send_body(socket, runtime, &body).await)
        }
        Outcome::Remount(body) => {
            let _ = send_body(socket, runtime, &body).await;
            false
        }
        Outcome::Close => false,
    }
}
