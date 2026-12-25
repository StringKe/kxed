use super::ask_lanes::LanePermit;
use super::{CloseReason, CreditLease, PeerSession, RemoteInbound, ReplyPermit};
use crate::fabric::budget::Budgeted;
use crate::fabric::codec::{Frame, encode_wire};
use crate::fabric::executor::{AbandonableAsk, route_tell_contained};
use crate::fabric::metrics::InboundDrop;
use crate::fabric::types::{
    AskHandlerError, Envelope, HANDLER_PANIC_PAYLOAD, MailboxHandler, Reject, ReplyParts,
};
use bytes::Bytes;
use futures_util::FutureExt;
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(super) fn execute_remote_tell(
    session: &PeerSession,
    handler: &dyn MailboxHandler,
    received: Budgeted<RemoteInbound>,
) {
    let (inbound, bytes) = received.into_parts();
    let RemoteInbound {
        envelope,
        is_ask,
        lease,
        credit,
        reply,
        cancel,
    } = inbound;
    debug_assert!(!is_ask);
    debug_assert!(reply.is_none());
    debug_assert!(cancel.is_none());
    route_tell_contained(handler, envelope, &session.metrics, Some(session.peer));
    drop((bytes, lease, credit, reply));
}

pub(super) async fn execute_remote_ask(
    session: Arc<PeerSession>,
    handler: Arc<dyn MailboxHandler>,
    ask_handlers: Arc<Semaphore>,
    received: Budgeted<RemoteInbound>,
) {
    let permits = {
        let inbound = received.item();
        let cancel = inbound.cancel.as_ref().expect("ask has cancellation guard");
        let kind = inbound.envelope.envelope().kind;
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            permits = acquire_ask_permits(&session, kind, ask_handlers) => permits,
        }
    };
    match permits {
        Some(permits) => spawn_remote_ask(session, handler, permits, received),
        None => {
            let (inbound, _bytes) = received.into_parts();
            let reply = inbound.reply.expect("ask has reply permit");
            let _ = reply.enqueue(
                &session,
                encode_wire(Frame::Reject {
                    id: inbound.envelope.corr,
                    ask: true,
                    reason: Reject::Closed,
                }),
                inbound.credit,
            );
        }
    }
}

/// 两级额度都能立即取得时直接交给执行器，省去 consumer 排队与唤醒；取不到时原样交还排队。
pub(super) fn try_spawn_remote_ask(
    session: &Arc<PeerSession>,
    handler: &Arc<dyn MailboxHandler>,
    ask_handlers: &Arc<Semaphore>,
    received: Budgeted<RemoteInbound>,
) -> Option<Budgeted<RemoteInbound>> {
    let kind = received.item().envelope.envelope().kind;
    let Ok(local) = session.ask_lanes.try_acquire(kind) else {
        return Some(received);
    };
    let Ok(global) = ask_handlers.clone().try_acquire_owned() else {
        return Some(received);
    };
    spawn_remote_ask(session.clone(), handler.clone(), (local, global), received);
    None
}

/// 控制面 ask 不进业务 ask 的 FIFO，也不等额度：取不到独立额度就回 Busy，由调用方退避重发。
pub(super) fn spawn_control_ask(
    session: &Arc<PeerSession>,
    handler: &Arc<dyn MailboxHandler>,
    ask_handlers: &Arc<Semaphore>,
    received: Budgeted<RemoteInbound>,
) {
    let permits = session
        .ask_lanes
        .try_acquire_control()
        .and_then(|local| Ok((local, ask_handlers.clone().try_acquire_owned()?)));
    let reason = match permits {
        Ok(permits) => {
            return spawn_remote_ask(session.clone(), handler.clone(), permits, received);
        }
        Err(tokio::sync::TryAcquireError::NoPermits) => Reject::Busy,
        Err(tokio::sync::TryAcquireError::Closed) => Reject::Closed,
    };
    let (
        RemoteInbound {
            envelope,
            reply,
            credit,
            ..
        },
        _bytes,
    ) = received.into_parts();
    if reject_inbound(session, envelope.envelope(), true, reason, reply, credit).is_err() {
        session.close(CloseReason::Internal);
    }
}

fn spawn_remote_ask<P: Send + 'static>(
    session: Arc<PeerSession>,
    handler: Arc<dyn MailboxHandler>,
    permits: P,
    received: Budgeted<RemoteInbound>,
) {
    let (inbound, bytes) = received.into_parts();
    let RemoteInbound {
        envelope,
        is_ask,
        lease,
        credit,
        reply,
        cancel,
    } = inbound;
    debug_assert!(is_ask);
    let reply = reply.expect("ask has reply permit");
    let cancel = cancel.expect("ask has cancellation guard");
    let executor_session = session.clone();
    let failure_session = session.clone();
    executor_session.ask_tasks.spawn(
        async move {
            let corr = envelope.corr;
            let kind = envelope.kind;
            let peer = session.peer;
            let handler_future = std::panic::AssertUnwindSafe(async move {
                AbandonableAsk::new(kind, handler.on_ask_parts(envelope)).await
            })
            .catch_unwind();
            tokio::pin!(handler_future);
            let handler_result = tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                result = &mut handler_future => result,
            };
            let frame = match handler_result {
                Ok(Ok(parts))
                    if parts.metadata().len() <= crate::fabric::types::MAX_METADATA
                        && parts.payload().len() <= crate::fabric::types::MAX_PAYLOAD =>
                {
                    encode_wire(Frame::Reply {
                        corr,
                        ok: true,
                        parts,
                    })
                }
                Ok(Err(AskHandlerError::Handler(payload)))
                    if payload.len() <= crate::fabric::types::MAX_PAYLOAD =>
                {
                    encode_wire(Frame::Reply {
                        corr,
                        ok: false,
                        parts: ReplyParts::plain(payload).expect("validated handler error"),
                    })
                }
                Ok(Ok(_))
                | Ok(Err(AskHandlerError::Handler(_)))
                | Ok(Err(AskHandlerError::TooLarge)) => encode_wire(Frame::ReplyTooLarge { corr }),
                Err(_) => {
                    tracing::error!(%peer, corr, wire_kind = kind, "fabric remote ask handler panicked");
                    encode_wire(Frame::Reply {
                        corr,
                        ok: false,
                        parts: ReplyParts::plain(Bytes::from_static(HANDLER_PANIC_PAYLOAD))
                            .expect("static panic payload"),
                    })
                }
            };
            if reply.enqueue(&session, frame, credit).is_err() {
                session.close(CloseReason::Internal);
            }
            drop((permits, bytes, lease, cancel));
        },
        move || {
            (failure_session.failure_hook)(format!(
                "Fabric Ask execution from {} panicked",
                failure_session.peer
            ));
            failure_session.close(CloseReason::Internal);
        },
    );
}

/// 两个 permit 的生命周期必须与 inbound lease、byte permit 和远程 CreditLease 相同，所以一起取、一起在 handler 结束后释放。
/// 先取 session 本地额度再取全局额度：没有本地上限时，一个对端压满在途 ask 就能占尽全局池，其它 session 的信用归还一并停止。
async fn acquire_ask_permits(
    session: &PeerSession,
    kind: u16,
    ask_handlers: Arc<Semaphore>,
) -> Option<(LanePermit, OwnedSemaphorePermit)> {
    let local = session.ask_lanes.acquire(kind).await?;
    let global = ask_handlers.acquire_owned().await.ok()?;
    // 等待全局额度期间 session 可能已关闭入站 ask 队列，拿到额度后需再次确认通道未关。
    if session.ask_lanes.is_closed() {
        return None;
    }
    Some((local, global))
}

pub(super) fn reject_inbound(
    session: &PeerSession,
    envelope: &Envelope,
    ask: bool,
    reason: Reject,
    reply: Option<ReplyPermit>,
    credit: CreditLease,
) -> Result<(), ()> {
    reject_counted(
        session,
        envelope,
        ask,
        reason,
        InboundDrop::from_reject(reason),
        reply,
        credit,
    )
}

fn reject_counted(
    session: &PeerSession,
    envelope: &Envelope,
    ask: bool,
    reason: Reject,
    counted: InboundDrop,
    reply: Option<ReplyPermit>,
    credit: CreditLease,
) -> Result<(), ()> {
    session.metrics.record_inbound_drop(counted);
    if !ask && !envelope.want_ack {
        return Ok(());
    }
    // 本机专用值没有 wire 编号；对端只需知道 handler 未执行，按 Closed 上报。
    let reason = match reason {
        Reject::PeerDead | Reject::Encode => Reject::Closed,
        reason => reason,
    };
    reply
        .ok_or(())?
        .enqueue(
            session,
            encode_wire(Frame::Reject {
                id: if ask { envelope.corr } else { envelope.id },
                ask,
                reason,
            }),
            credit,
        )
        .map_err(|_| ())
}

/// admission 回调 panic 与 Tell route、Ask handler 的 panic 一样只丢这一帧：
/// Ask 回 handler panic，要回执的 Tell 回 `NoRoute`，session 继续服务。
pub(super) fn reject_panicked(
    session: &PeerSession,
    envelope: &Envelope,
    ask: bool,
    reply: Option<ReplyPermit>,
    credit: CreditLease,
) -> Result<(), ()> {
    if session.metrics.warn_permit(envelope.kind) {
        let (peer, wire_kind) = (session.peer, envelope.kind);
        tracing::error!(%peer, wire_kind, "fabric inbound admission panicked");
    }
    if !ask {
        return reject_counted(
            session,
            envelope,
            false,
            Reject::NoRoute,
            InboundDrop::Panic,
            reply,
            credit,
        );
    }
    session.metrics.record_inbound_drop(InboundDrop::Panic);
    let frame = encode_wire(Frame::Reply {
        corr: envelope.corr,
        ok: false,
        parts: ReplyParts::plain(Bytes::from_static(HANDLER_PANIC_PAYLOAD))
            .expect("static panic payload"),
    });
    reply
        .ok_or(())?
        .enqueue(session, frame, credit)
        .map_err(|_| ())
}

pub(super) fn drop_oldest_inbound(
    session: &PeerSession,
    dropped: Budgeted<RemoteInbound>,
) -> Result<(), ()> {
    let RemoteInbound {
        envelope,
        is_ask,
        reply,
        credit,
        ..
    } = dropped.release();
    if is_ask {
        reject_counted(
            session,
            &envelope,
            true,
            Reject::Busy,
            InboundDrop::DropOldest,
            reply,
            credit,
        )
    } else {
        session.metrics.record_inbound_drop(InboundDrop::DropOldest);
        Ok(())
    }
}
