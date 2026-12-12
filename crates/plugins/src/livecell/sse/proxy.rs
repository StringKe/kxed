//! 跨节点 SSE 推送代理：复用 WS 的 `AttachLease`、`handshake`、`OwnerAbsence` 与 `LivecellForward` 推送通道。

use super::access::{AccessOutcome, SseAccess};
use super::rebind::{RebindRequest, RebindResult, StreamRegistration};
use super::writer::SseWriter;
use crate::livecell::forward::{
    expired_response_body, gone_response_body, lagged_push_body, leave_hold,
    unavailable_response_body, ForwardFailure, LcOp, LcReply, LivecellForward,
};
use crate::livecell::mesh::OwnerId;
use crate::livecell::socket::absence::OwnerAbsence;
use crate::livecell::socket::lease::handshake;
use bytes::Bytes;
use kxed_livecell::{ClientMessage, Viewer};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::time::Instant;

pub(crate) struct ProxyStreamArgs {
    pub(crate) writer: SseWriter,
    pub(crate) forward: Arc<LivecellForward>,
    pub(crate) owner: OwnerId,
    pub(crate) viewer: Viewer,
    pub(crate) access: SseAccess,
    pub(crate) message: ClientMessage,
    pub(crate) rebind_rx: mpsc::Receiver<RebindRequest>,
    pub(crate) _registration: StreamRegistration,
}

pub(crate) async fn run_proxy(args: ProxyStreamArgs) {
    let ProxyStreamArgs {
        writer,
        forward,
        owner,
        viewer,
        mut access,
        message,
        mut rebind_rx,
        _registration,
    } = args;
    let Ok(raw) = serde_json::to_vec(&message) else {
        return;
    };
    let Some((lease, mut pushes, reply)) = handshake(&forward, owner, &viewer, raw).await else {
        return;
    };
    let page = message.page.clone();
    let revision = message.revision;
    let event_id = message.event_id.clone();
    let handshake_body = match resolve_handshake(
        &forward, owner, &viewer, reply, &page, revision, &event_id,
    )
    .await
    {
        HandshakeOutcome::Body(body) => body,
        HandshakeOutcome::Remount(body) => {
            let _ = writer.send_data(String::from_utf8_lossy(&body)).await;
            return;
        }
        HandshakeOutcome::Close => return,
    };
    if writer
        .send_data(String::from_utf8_lossy(&handshake_body))
        .await
        .is_err()
    {
        return;
    }
    let mut membership = forward.subscribe_membership();
    let ttl = forward.connection_idle_timeout();
    let mut absence = OwnerAbsence::new(leave_hold(ttl), ttl);
    absence.observe(forward.owner_live(owner), Instant::now());
    let mut keepalive = tokio::time::interval(ttl / 3);
    keepalive.tick().await;
    loop {
        tokio::select! {
            message = pushes.frames.recv() => {
                let Some(frames) = message else {
                    return;
                };
                if !matches!(access.authorize(&writer, &page).await, AccessOutcome::Authorized) {
                    return;
                }
                if pushes.take_lagged() {
                    let lagged = lagged_push_body(&page, revision, &event_id);
                    if writer.send_data(String::from_utf8_lossy(&lagged)).await.is_err() {
                        return;
                    }
                }
                for frame in frames {
                    if writer.send_data(frame).await.is_err() {
                        return;
                    }
                }
            }
            () = pushes.lagging.notified() => {
                if !pushes.take_lagged() {
                    continue;
                }
                if !matches!(access.authorize(&writer, &page).await, AccessOutcome::Authorized) {
                    return;
                }
                let lagged = lagged_push_body(&page, revision, &event_id);
                if writer.send_data(String::from_utf8_lossy(&lagged)).await.is_err() {
                    return;
                }
            }
            changed = membership.changed() => {
                if changed.is_err() {
                    emit_owner_gone(&writer, &forward, &page, revision, &event_id).await;
                    return;
                }
                absence.observe(forward.owner_live(owner), Instant::now());
            }
            () = absence.elapsed() => {
                emit_owner_gone(&writer, &forward, &page, revision, &event_id).await;
                return;
            }
            _ = keepalive.tick() => {
                if !matches!(access.authorize(&writer, &page).await, AccessOutcome::Authorized) {
                    return;
                }
                let sent = forward.tell_socket(owner, LcOp::Message, lease.channel(), Bytes::new());
                absence.observe_delivery(sent.is_ok(), Instant::now());
            }
            _ = pushes.vacated.notified() => {
                if forward.is_recovery_enabled() {
                    let body = unavailable_response_body(&page, revision, Some(&event_id));
                    let _ = writer.send_data(String::from_utf8_lossy(&body)).await;
                }
                return;
            }
            Some(request) = rebind_rx.recv() => {
                // 跨节点代理流不热切绑，优雅关闭并通知客户端按新 page 重连。
                let _ = request.reply.send(RebindResult::ReconnectRequired);
                return;
            }
        }
    }
}

enum HandshakeOutcome {
    Body(Bytes),
    Remount(Bytes),
    Close,
}

async fn resolve_handshake(
    forward: &Arc<LivecellForward>,
    owner: OwnerId,
    viewer: &Viewer,
    reply: Result<(LcReply, Bytes), ForwardFailure>,
    page: &str,
    revision: u64,
    event_id: &str,
) -> HandshakeOutcome {
    forward.record_socket_reply(LcOp::Connect, &reply);
    match reply {
        Ok((
            LcReply::Inline {
                http_status: 200, ..
            },
            body,
        )) => HandshakeOutcome::Body(body),
        Ok((reply @ LcReply::Stream { .. }, _)) => {
            match forward.fetch_stream(owner, &reply, viewer).await {
                Ok((200, _, body)) => {
                    forward.record_ok(LcOp::Connect);
                    HandshakeOutcome::Body(body)
                }
                Ok(_) => HandshakeOutcome::Close,
                Err(failure) => {
                    forward.record_failure(LcOp::Connect, &failure);
                    HandshakeOutcome::Close
                }
            }
        }
        Ok((LcReply::Missing, _)) if forward.is_recovery_enabled() => {
            HandshakeOutcome::Remount(gone_response_body(page, revision, Some(event_id)))
        }
        Ok((LcReply::Draining, _)) if forward.is_recovery_enabled() => {
            HandshakeOutcome::Remount(unavailable_response_body(page, revision, Some(event_id)))
        }
        Err(failure) if failure.owner_stopped() && forward.is_recovery_enabled() => {
            HandshakeOutcome::Remount(unavailable_response_body(page, revision, Some(event_id)))
        }
        Ok((LcReply::Missing, _)) => {
            HandshakeOutcome::Remount(expired_response_body(page, revision, event_id))
        }
        _ => HandshakeOutcome::Close,
    }
}

async fn emit_owner_gone(
    writer: &SseWriter,
    forward: &LivecellForward,
    page: &str,
    revision: u64,
    event_id: &str,
) {
    if forward.is_recovery_enabled() {
        let body = gone_response_body(page, revision, Some(event_id));
        let _ = writer.send_data(String::from_utf8_lossy(&body)).await;
    }
}
