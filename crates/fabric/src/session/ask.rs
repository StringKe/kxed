use super::*;

pub(super) fn execute_remote_tell(
    session: &Session,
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
    let kind = envelope.kind;
    debug_assert!(reply.is_none());
    debug_assert!(cancel.is_none());
    let routed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        handler.route_tell_parts(envelope)
    }));
    match routed {
        Ok(Ok(())) => {}
        Ok(Err(reason)) => {
            session.metrics.inbound_drop.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(peer = %session.peer, kind, ?reason, "fabric Tell route rejected");
        }
        Err(_) => {
            tracing::error!(peer = %session.peer, kind, "fabric remote tell route panicked");
            session.close();
        }
    }
    drop((bytes, lease, credit, reply));
}

pub(super) async fn execute_remote_ask(
    session: &Session,
    handler: &dyn MailboxHandler,
    ask_handlers: &Semaphore,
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
    let permit = tokio::select! {
        biased;
        _ = cancel.cancelled() => return,
        permit = ask_handlers.acquire() => match permit {
            Ok(permit) => permit,
            Err(_) => {
            let _ = reply.enqueue(
                session,
                encode_wire(Frame::Reject {
                    id: envelope.corr,
                    ask: true,
                    reason: Reject::Closed,
                }),
            );
            return;
            }
        },
    };
    let corr = envelope.corr;
    let kind = envelope.kind;
    let peer = session.peer;
    let handler_future =
        std::panic::AssertUnwindSafe(async move { handler.on_ask_parts(envelope).await })
            .catch_unwind();
    tokio::pin!(handler_future);
    let handler_result = tokio::select! {
        biased;
        _ = cancel.cancelled() => return,
        result = &mut handler_future => result,
    };
    let frame = match handler_result {
        Ok(Ok(parts))
            if parts.metadata().len() <= crate::types::MAX_METADATA
                && parts.payload().len() <= crate::types::MAX_PAYLOAD =>
        {
            encode_wire(Frame::Reply {
                corr,
                ok: true,
                parts,
            })
        }
        Ok(Err(AskHandlerError::Handler(payload)))
            if payload.len() <= crate::types::MAX_PAYLOAD =>
        {
            encode_wire(Frame::Reply {
                corr,
                ok: false,
                parts: ReplyParts::plain(payload).expect("validated handler error"),
            })
        }
        Ok(Ok(_)) | Ok(Err(AskHandlerError::Handler(_))) | Ok(Err(AskHandlerError::TooLarge)) => {
            encode_wire(Frame::ReplyTooLarge { corr })
        }
        Err(_) => {
            tracing::error!(%peer, corr, kind, "fabric remote ask handler panicked");
            encode_wire(Frame::Reply {
                corr,
                ok: false,
                parts: ReplyParts::plain(Bytes::from_static(HANDLER_PANIC_PAYLOAD))
                    .expect("static panic payload"),
            })
        }
    };
    if reply.enqueue(session, frame).is_err() {
        session.close();
    }
    drop((permit, bytes, lease, credit, cancel));
}

pub(super) fn reject_inbound(
    session: &Session,
    envelope: &Envelope,
    ask: bool,
    reason: Reject,
    reply: Option<ReplyPermit>,
) -> Result<(), ()> {
    session.metrics.inbound_drop.fetch_add(1, Ordering::Relaxed);
    if !ask && !envelope.want_ack {
        return Ok(());
    }
    let reason = if reason == Reject::PeerDead {
        Reject::Closed
    } else {
        reason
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
        )
        .map_err(|_| ())
}

pub(super) fn drop_oldest_inbound(
    session: &Session,
    dropped: Budgeted<RemoteInbound>,
) -> Result<(), ()> {
    let RemoteInbound {
        envelope,
        is_ask,
        reply,
        ..
    } = dropped.release();
    if is_ask {
        reject_inbound(session, &envelope, true, Reject::Busy, reply)
    } else {
        session.metrics.inbound_drop.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}
