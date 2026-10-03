use super::{
    consume_inbound, dispatch_direct, enqueue_inbound, inbound_charge, kind_refusal,
    reject_inbound, reject_panicked, CloseReason, CreditLease, RemoteAskGuard,
    RemoteAskRegistration, ReplyPermit, Session,
};
use crate::ask_table::Settle;
use crate::budget::Budgeted;
use crate::codec::{decode_rest, Frame, MAX_FRAME_REST};
use crate::inbound::InboundLease;
use crate::types::{AskErr, EnvelopeParts, InboundMode, MailboxHandler, Reject, APP_INBOUND};
use bytes::{Buf, Bytes, BytesMut};
use flume::bounded;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::io::AsyncReadExt;
use tokio::sync::Semaphore;

pub(super) struct RemoteInbound {
    pub(super) envelope: EnvelopeParts,
    pub(super) is_ask: bool,
    pub(super) lease: InboundLease,
    pub(super) credit: CreditLease,
    pub(super) reply: Option<ReplyPermit>,
    pub(super) cancel: Option<RemoteAskGuard>,
}

pub(super) async fn reader<R: tokio::io::AsyncRead + Unpin>(
    session: Arc<Session>,
    mut reader: R,
    handler: Arc<dyn MailboxHandler>,
    ask_handlers: Arc<Semaphore>,
) {
    let (in_tx, in_rx) = bounded::<Budgeted<RemoteInbound>>(APP_INBOUND);
    let overflow_rx = in_rx.clone();
    let backlog = Arc::new(AtomicUsize::new(0));
    let consumer_session = session.clone();
    let consumer_handler = handler.clone();
    let consumer_asks = ask_handlers.clone();
    let consumer_backlog = backlog.clone();
    let consumer = tokio::spawn(async move {
        consume_inbound(
            consumer_session,
            in_rx,
            consumer_handler,
            consumer_asks,
            consumer_backlog,
        )
        .await;
    });
    session.register_task("consumer", consumer, false);

    let mut buffer = BytesMut::with_capacity(8 * 1024);
    loop {
        if session.is_closed() {
            return;
        }
        let rest = match read_frame(&mut reader, &mut buffer).await {
            Ok(rest) => rest,
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                tracing::error!(peer = %session.peer, error = %error, "invalid fabric frame");
                session.close(CloseReason::Protocol);
                return;
            }
            Err(error) => {
                tracing::debug!(peer = %session.peer, error = %error, "fabric session read ended");
                session.close(CloseReason::ReadError);
                return;
            }
        };
        match decode_rest(rest) {
            Ok(Frame::Credit(count)) => {
                if !session.add_credit(count) {
                    tracing::error!(peer = %session.peer, count, "invalid Fabric credit grant");
                    session.close(CloseReason::Protocol);
                    return;
                }
            }
            // 继续读到 EOF：对端宣告离开后仍会把已排队的帧写完。
            Ok(Frame::Departing) => session.mark_peer_departed(),
            Ok(Frame::AckBatch(ids)) => {
                if let Some(route) = session.settle_route() {
                    let foreign = session.acks.complete_batch(session.peer, route, ids.iter());
                    for _ in 0..foreign {
                        record_foreign(&session, None);
                    }
                }
            }
            Ok(Frame::Reject { id, ask, reason }) => {
                let Some(route) = session.settle_route() else {
                    continue;
                };
                let outcome = if ask {
                    session
                        .asks
                        .complete_from(session.peer, route, id, Err(reason.into()))
                } else {
                    session
                        .acks
                        .remove_from(session.peer, route, id, reason.into())
                };
                record_settle(&session, outcome, id);
            }
            Ok(Frame::Reply { corr, ok, parts }) => {
                let Some(route) = session.settle_route() else {
                    continue;
                };
                let result = if ok {
                    Ok(parts)
                } else {
                    Err(AskErr::Handler(parts.into_parts().1))
                };
                let outcome = session
                    .asks
                    .complete_from(session.peer, route, corr, result);
                record_settle(&session, outcome, corr);
            }
            Ok(Frame::ReplyTooLarge { corr }) => {
                let Some(route) = session.settle_route() else {
                    continue;
                };
                let outcome =
                    session
                        .asks
                        .complete_from(session.peer, route, corr, Err(AskErr::TooLarge));
                record_settle(&session, outcome, corr);
            }
            Ok(Frame::CancelAsk { corr }) => {
                session
                    .metrics
                    .ask_cancel_received
                    .fetch_add(1, Ordering::Relaxed);
                if !session.remote_asks.cancel(corr) {
                    session
                        .metrics
                        .ask_cancel_unknown
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
            Ok(frame @ (Frame::Tell(_) | Frame::Ask(_))) => {
                let (mut envelope, is_ask) = match frame {
                    Frame::Tell(envelope) => (envelope, false),
                    Frame::Ask(envelope) => (envelope, true),
                    _ => unreachable!(),
                };
                envelope.envelope_mut().source = Some(session.peer);
                envelope.envelope_mut().source_generation = Some(session.generation);
                let mode = if is_ask {
                    InboundMode::RemoteAsk
                } else {
                    InboundMode::RemoteTell
                };
                let mut reply = if is_ask || envelope.want_ack {
                    match session.try_reserve_reply() {
                        Ok(reply) => Some(reply),
                        Err(reason) => {
                            tracing::error!(
                                peer = %session.peer,
                                ?reason,
                                "fabric reply admission failed"
                            );
                            session.close(CloseReason::Protocol);
                            return;
                        }
                    }
                } else {
                    None
                };
                let mut credit = session.credit_return.lease();
                let cancel = if is_ask {
                    match session.remote_asks.register(envelope.corr) {
                        RemoteAskRegistration::Active(cancel) => Some(cancel),
                        RemoteAskRegistration::Cancelled => {
                            drop((reply, credit));
                            continue;
                        }
                        RemoteAskRegistration::Rejected => {
                            if reject_inbound(
                                &session,
                                &envelope,
                                true,
                                Reject::Busy,
                                reply.take(),
                                credit,
                            )
                            .is_err()
                            {
                                session.close(CloseReason::Internal);
                                return;
                            }
                            continue;
                        }
                    }
                } else {
                    None
                };
                let Some(lease) = session.inbound.try_enter(envelope.kind) else {
                    let reason = session.inbound.refusal();
                    if reject_inbound(&session, &envelope, is_ask, reason, reply.take(), credit)
                        .is_err()
                    {
                        session.close(CloseReason::Internal);
                        return;
                    }
                    continue;
                };
                if let Some(reason) = kind_refusal(&session, envelope.kind) {
                    if reject_inbound(&session, &envelope, is_ask, reason, reply.take(), credit)
                        .is_err()
                    {
                        session.close(CloseReason::Internal);
                        return;
                    }
                    continue;
                }
                let Some(bytes) = session
                    .inbound_app_budget
                    .try_acquire(inbound_charge(&envelope))
                else {
                    if reject_inbound(
                        &session,
                        &envelope,
                        is_ask,
                        Reject::Busy,
                        reply.take(),
                        credit,
                    )
                    .is_err()
                    {
                        session.close(CloseReason::Internal);
                        return;
                    }
                    continue;
                };
                let admitted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handler.admit_envelope_parts(mode, &mut envelope)
                }));
                if !matches!(admitted, Ok(Ok(()))) {
                    let rejected = match admitted {
                        Ok(Err(reason)) => reject_inbound(
                            &session,
                            &envelope,
                            is_ask,
                            reason,
                            reply.take(),
                            credit,
                        ),
                        _ => reject_panicked(&session, &envelope, is_ask, reply.take(), credit),
                    };
                    if rejected.is_err() {
                        session.close(CloseReason::Internal);
                        return;
                    }
                    continue;
                }
                let ack = (!is_ask && envelope.want_ack).then(|| (envelope.id, credit.share()));
                let inbound = RemoteInbound {
                    envelope,
                    is_ask,
                    lease,
                    credit,
                    reply: is_ask.then(|| reply.take().expect("ask reply permit")),
                    cancel,
                };
                let direct = dispatch_direct(
                    &session,
                    &handler,
                    &ask_handlers,
                    &backlog,
                    Budgeted::new(inbound, bytes),
                );
                if let Some(queued) = direct {
                    backlog.fetch_add(1, Ordering::AcqRel);
                    if enqueue_inbound(session.as_ref(), &in_tx, &overflow_rx, &backlog, queued)
                        .is_err()
                    {
                        session.close(CloseReason::Internal);
                        return;
                    }
                }
                if let Some((id, credit)) = ack {
                    drop(reply);
                    if session.queue_ack(id, credit).await.is_err() {
                        session.close(CloseReason::Internal);
                        return;
                    }
                }
            }
            Err(error) => {
                tracing::error!(peer = %session.peer, error = ?error, "invalid fabric frame");
                session.close(CloseReason::Protocol);
                return;
            }
        }
    }
}

/// corr 由发起方从 1 起自增，完全可预测；只要有一条 session 的对端就能猜到它。
/// 因此非本 session 登记的结算一律丢弃并计数，不给业务返回伪造结果。
fn record_settle(session: &Session, outcome: Settle, corr: u128) {
    if outcome == Settle::Foreign {
        record_foreign(session, Some(corr));
    }
}

fn record_foreign(session: &Session, corr: Option<u128>) {
    match session.metrics.record_foreign_settle(Instant::now()) {
        Some(suppressed) => tracing::warn!(
            peer = %session.peer,
            corr,
            suppressed,
            "fabric settlement from a foreign session dropped"
        ),
        None => tracing::debug!(
            peer = %session.peer,
            corr,
            "fabric settlement from a foreign session dropped"
        ),
    }
}

pub(super) async fn read_frame<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
    buffer: &mut BytesMut,
) -> std::io::Result<Bytes> {
    loop {
        if buffer.len() >= 4 {
            let mut prefix = &buffer[..4];
            let length = prefix.get_u32_le() as usize;
            if length == 0 || length > MAX_FRAME_REST {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "fabric frame length",
                ));
            }
            if buffer.len() >= 4 + length {
                let _ = buffer.split_to(4);
                return Ok(buffer.split_to(length).freeze());
            }
        }
        buffer.reserve(4096);
        let count = reader.read_buf(buffer).await?;
        if count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "fabric session eof",
            ));
        }
    }
}
