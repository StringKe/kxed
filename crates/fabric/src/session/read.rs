use super::*;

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
    let consumer_session = session.clone();
    let consumer_handler = handler.clone();
    let consumer = tokio::spawn(async move {
        consume_inbound(consumer_session, in_rx, consumer_handler, ask_handlers).await;
    });
    session.register_task("consumer", consumer, false);

    let mut buffer = BytesMut::with_capacity(BATCH_BYTES);
    loop {
        if session.is_closed() {
            return;
        }
        let rest = match read_frame(&mut reader, &mut buffer).await {
            Ok(rest) => rest,
            Err(error) => {
                tracing::debug!(peer = %session.peer, error = %error, "fabric session read ended");
                session.close();
                return;
            }
        };
        match decode_rest(rest) {
            Ok(Frame::Credit(count)) => {
                if !session.add_credit(count) {
                    tracing::error!(peer = %session.peer, count, "invalid Fabric credit grant");
                    session.close();
                    return;
                }
            }
            // 继续读到 EOF：对端宣告离开后仍会把已排队的帧写完。
            Ok(Frame::Departing) => session.mark_peer_departed(),
            Ok(Frame::AckBatch(ids)) => {
                if let Some(route) = session.settle_route() {
                    session.acks.complete_batch(session.peer, route, ids.iter());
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
                            session.close();
                            return;
                        }
                    }
                } else {
                    None
                };
                let credit = session.credit_return.lease();
                let cancel = if is_ask {
                    match session.remote_asks.register(envelope.corr) {
                        RemoteAskRegistration::Active(cancel) => Some(cancel),
                        RemoteAskRegistration::Cancelled => {
                            drop((reply, credit));
                            continue;
                        }
                        RemoteAskRegistration::Rejected => {
                            if reject_inbound(&session, &envelope, true, Reject::Busy, reply.take())
                                .is_err()
                            {
                                session.close();
                                return;
                            }
                            continue;
                        }
                    }
                } else {
                    None
                };
                let Some(lease) = session.inbound.try_enter() else {
                    if reject_inbound(&session, &envelope, is_ask, Reject::Busy, reply.take())
                        .is_err()
                    {
                        session.close();
                        return;
                    }
                    continue;
                };
                if !(session.accepting)(envelope.kind) {
                    if reject_inbound(&session, &envelope, is_ask, Reject::Busy, reply.take())
                        .is_err()
                    {
                        session.close();
                        return;
                    }
                    continue;
                }
                let Some(bytes) = session
                    .inbound_app_budget
                    .try_acquire(encoded_envelope_parts_len(&envelope))
                else {
                    if reject_inbound(&session, &envelope, is_ask, Reject::Busy, reply.take())
                        .is_err()
                    {
                        session.close();
                        return;
                    }
                    continue;
                };
                if let Err(reason) = handler.admit_envelope_parts(mode, &mut envelope) {
                    if reject_inbound(&session, &envelope, is_ask, reason, reply.take()).is_err() {
                        session.close();
                        return;
                    }
                    continue;
                }
                let ack_id = (!is_ask && envelope.want_ack).then_some(envelope.id);
                let inbound = RemoteInbound {
                    envelope,
                    is_ask,
                    lease,
                    credit,
                    reply: is_ask.then(|| reply.take().expect("ask reply permit")),
                    cancel,
                };
                if enqueue_inbound(
                    session.as_ref(),
                    &in_tx,
                    &overflow_rx,
                    Budgeted::new(inbound, bytes),
                )
                .is_err()
                {
                    session.close();
                    return;
                }
                if let Some(id) = ack_id {
                    drop(reply);
                    if session.queue_ack(id).await.is_err() {
                        session.close();
                        return;
                    }
                }
            }
            Err(error) => {
                tracing::error!(peer = %session.peer, error = ?error, "invalid fabric frame");
                session.close();
                return;
            }
        }
    }
}

/// corr 由发起方从 1 起自增，完全可预测；只要有一条 session 的对端就能猜到它。
/// 因此非本 session 登记的结算一律丢弃并计数，不给业务返回伪造结果。
fn record_settle(session: &Session, outcome: Settle, corr: u128) {
    if outcome == Settle::Foreign {
        session
            .metrics
            .foreign_settle
            .fetch_add(1, Ordering::Relaxed);
        tracing::warn!(
            peer = %session.peer,
            corr,
            "fabric settlement from a foreign session dropped"
        );
    }
}

fn enqueue_inbound(
    session: &Session,
    sender: &Sender<Budgeted<RemoteInbound>>,
    overflow: &Receiver<Budgeted<RemoteInbound>>,
    mut queued: Budgeted<RemoteInbound>,
) -> Result<(), ()> {
    loop {
        match sender.try_send(queued) {
            Ok(()) => return Ok(()),
            Err(TrySendError::Disconnected(_)) => return Err(()),
            Err(TrySendError::Full(returned)) => queued = returned,
        }
        match overflow.try_recv() {
            Ok(dropped) => drop_oldest_inbound(session, dropped)?,
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return Err(()),
        }
    }
}

async fn consume_inbound(
    session: Arc<Session>,
    receiver: Receiver<Budgeted<RemoteInbound>>,
    handler: Arc<dyn MailboxHandler>,
    ask_handlers: Arc<Semaphore>,
) {
    let mut ask_futures = FuturesUnordered::new();
    let mut input_open = true;
    loop {
        if session.is_closed() {
            return;
        }
        if !input_open {
            while ask_futures.next().await.is_some() {}
            return;
        }
        let mut wake = std::pin::pin!(session.close_notify.notified());
        let _ = wake.as_mut().enable();
        let paused = session.pause_app.load(Ordering::Acquire) && !session.is_closed();
        tokio::select! {
            received = receiver.recv_async(), if !paused => match received {
                Ok(received) if received.item().is_ask => {
                    ask_futures.push(execute_remote_ask(
                        session.as_ref(),
                        handler.as_ref(),
                        ask_handlers.as_ref(),
                        received,
                    ));
                }
                Ok(received) => {
                    execute_remote_tell(session.as_ref(), handler.as_ref(), received);
                }
                Err(_) => input_open = false,
            },
            _ = ask_futures.next(), if !ask_futures.is_empty() => {}
            _ = wake.as_mut() => {
                if session.is_closed() {
                    return;
                }
            }
        }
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
