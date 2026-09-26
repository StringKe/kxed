use crate::handle::*;

impl FabricHandle {
    /// 与 `tell(Dest::Topic)` 同一次扇出，另返回没有入队的 peer 数。部分失败时 `tell` 仍是 Ok，
    /// 靠反熵修复的调用方据此立即安排修复，而不是等下一次周期全量。
    #[doc(hidden)]
    pub fn tell_topic_missed(
        &self,
        topic: TopicId,
        kind: u16,
        payload: Bytes,
    ) -> Result<usize, Reject> {
        let envelope = Envelope {
            id: self.next_id(),
            corr: 0,
            kind,
            dest: Dest::Topic(topic.clone()),
            payload,
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
        };
        self.admit_tell(&envelope)?;
        self.tell_topic(topic, envelope)
    }

    /// 部分 peer Busy 只记 metric 并返回 Ok：整体 Err 会让调用方按失败重发，
    /// 对已经接纳的本机与其余 peer 造成重复投递。全部失败才是 Busy。
    pub(in crate::handle) fn tell_topic(
        &self,
        topic: TopicId,
        envelope: Envelope,
    ) -> Result<usize, Reject> {
        let peers = self.live_delivery_peers(envelope.kind);
        let mut failed = 0usize;
        let mut delivered = 0usize;
        if !peers.is_empty() {
            let kind = envelope.kind;
            let targets = self.remote_sessions_for_kind(peers.as_slice(), kind);
            let mut targets = targets.into_iter().peekable();
            let parts = EnvelopeParts::plain(envelope).expect("validated topic Tell");
            let mut frame = Some(encode_wire(Frame::Tell(parts)));
            while let Some(target) = targets.next() {
                let outbound = if targets.peek().is_none() {
                    frame.take().expect("topic frame is available")
                } else {
                    frame.as_ref().expect("topic frame is available").clone()
                };
                let result = target
                    .session
                    .and_then(|session| session.enqueue_wire(kind, outbound));
                if result.is_err() {
                    failed += 1;
                } else {
                    delivered += 1;
                }
            }
        }
        if failed > 0 {
            self.inner
                .metrics
                .topic_partial_busy
                .fetch_add(1, Ordering::Relaxed);
        }
        let result = if failed > 0 && delivered == 0 {
            Err(Reject::Busy)
        } else {
            Ok(())
        };
        self.record_tell_result(&Dest::Topic(topic), result)
            .map(|()| failed)
    }

    pub(in crate::handle) async fn tell_topic_acked(
        &self,
        topic: TopicId,
        envelope: Envelope,
        deadline: Duration,
    ) -> Result<(), AckErr> {
        let peers = self.live_delivery_peers(envelope.kind);
        let id = envelope.id;
        let mut receivers = VecDeque::with_capacity(peers.len());
        if !peers.is_empty() {
            let kind = envelope.kind;
            let targets = self.remote_sessions_for_kind(peers.as_slice(), kind);
            let mut targets = targets.into_iter().peekable();
            let parts = EnvelopeParts::plain(envelope).expect("validated topic Tell");
            let mut frame = Some(encode_wire(Frame::Tell(parts)));
            while let Some(target) = targets.next() {
                let peer = target.peer;
                let session = match target.session {
                    Ok(session) => session,
                    Err(error) => {
                        let ack_error = AckErr::from(error);
                        for (registered, _) in &receivers {
                            self.inner.acks.remove(*registered, id, ack_error.clone());
                        }
                        return Err(ack_error);
                    }
                };
                let permit = match session.reserve_app(
                    kind,
                    frame.as_ref().expect("topic frame is available").len(),
                ) {
                    Ok(permit) => permit,
                    Err(error) => {
                        let ack_error = AckErr::from(error);
                        for (registered, _) in &receivers {
                            self.inner.acks.remove(*registered, id, ack_error.clone());
                        }
                        return Err(ack_error);
                    }
                };
                let receiver =
                    match self
                        .inner
                        .acks
                        .insert(peer, session.route_token(), id, deadline)
                    {
                        Ok(receiver) => receiver,
                        Err(error) => {
                            for (registered, _) in &receivers {
                                self.inner.acks.remove(*registered, id, error.clone());
                            }
                            return Err(error);
                        }
                    };
                receivers.push_back((peer, receiver));
                let outbound = if targets.peek().is_none() {
                    frame.take().expect("topic frame is available")
                } else {
                    frame.as_ref().expect("topic frame is available").clone()
                };
                if let Err(error) = permit.enqueue(outbound) {
                    let ack_error = AckErr::from(error);
                    for (registered, _) in &receivers {
                        self.inner.acks.remove(*registered, id, ack_error.clone());
                    }
                    return Err(ack_error);
                }
            }
        }
        while let Some((peer, receiver)) = receivers.pop_front() {
            if let Err(error) = receiver.await.unwrap_or(Err(AckErr::Closed)) {
                for (pending, _) in &receivers {
                    self.inner.acks.remove(*pending, id, error.clone());
                }
                self.inner.acks.remove(peer, id, error.clone());
                return Err(error);
            }
        }
        self.inner.metrics.record_tell_ok(&Dest::Topic(topic));
        Ok(())
    }
}
