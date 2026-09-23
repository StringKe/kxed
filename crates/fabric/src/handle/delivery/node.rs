use crate::handle::*;

impl FabricHandle {
    pub(in crate::handle) fn next_id(&self) -> u128 {
        self.inner.next_id.fetch_add(1, Ordering::Relaxed) as u128
    }

    pub(in crate::handle) fn envelope_too_large(&self, envelope: &Envelope) -> bool {
        let local = matches!(&envelope.dest, Dest::Local)
            || matches!(&envelope.dest, Dest::Node(node) if *node == self.inner.local_id);
        if local {
            envelope.payload.len() > MAX_PAYLOAD
        } else {
            validate_envelope(envelope).is_err()
        }
    }

    pub(in crate::handle) fn local_tell(&self, mut envelope: Envelope) -> Result<(), Reject> {
        envelope.source = Some(self.inner.local_id);
        envelope.source_generation = Some(self.inner.generation);
        envelope.route_applied = false;
        let parts = EnvelopeParts::plain(envelope)?;
        self.local_tell_parts(parts)
    }

    pub(in crate::handle) fn local_tell_parts(
        &self,
        mut parts: EnvelopeParts,
    ) -> Result<(), Reject> {
        if !capabilities_allow_kind(self.inner.capabilities, parts.kind)
            || !kind_is_accepted(self.is_accepting(), self.task_admission_gates(), parts.kind)
        {
            return self.record_tell_result(&parts.dest, Err(Reject::Busy));
        }
        parts.envelope_mut().source = Some(self.inner.local_id);
        parts.envelope_mut().source_generation = Some(self.inner.generation);
        parts.envelope_mut().route_applied = false;
        let dest = parts.dest.clone();
        let Some(lease) = self.inner.inbound.try_enter() else {
            return self.record_tell_result(&dest, Err(Reject::Closed));
        };
        let result = self
            .inner
            .handler
            .admit_envelope_parts(InboundMode::LocalTell, &mut parts)
            .and_then(|()| {
                let bytes = self
                    .inner
                    .local_budget
                    .try_acquire(encoded_envelope_parts_len(&parts))
                    .ok_or(Reject::Busy)?;
                self.inner
                    .local_tx
                    .try_send(Budgeted::new(LocalMsg::Tell(parts, lease), bytes))
                    .map_err(|error| match error {
                        TrySendError::Full(_) => Reject::Busy,
                        TrySendError::Disconnected(_) => Reject::Closed,
                    })
            });
        let result = match result {
            Ok(()) => Ok(()),
            Err(error) => Err(error),
        };
        self.record_tell_result(&dest, result)
    }

    pub(in crate::handle) fn remote_tell(
        &self,
        peer: NodeId,
        envelope: Envelope,
    ) -> Result<(), Reject> {
        let dest = envelope.dest.clone();
        let result = self.remote_enqueue(peer, envelope);
        self.record_tell_result(&dest, result)
    }

    fn remote_enqueue(&self, peer: NodeId, envelope: Envelope) -> Result<(), Reject> {
        let parts = EnvelopeParts::plain(envelope)?;
        self.remote_enqueue_parts(peer, parts)
    }

    pub(in crate::handle) fn remote_enqueue_parts(
        &self,
        peer: NodeId,
        parts: EnvelopeParts,
    ) -> Result<(), Reject> {
        let kind = parts.kind;
        let session = self.remote_session_for_kind(peer, kind)?;
        let permit = session.reserve_app(kind, encoded_envelope_parts_len(&parts))?;
        permit.enqueue(encode_wire(Frame::Tell(parts)))
    }

    pub(in crate::handle) fn remote_session_for_kind(
        &self,
        peer: NodeId,
        kind: u16,
    ) -> Result<Arc<Session>, Reject> {
        let session = self
            .inner
            .sessions
            .lock()
            .get(&peer)
            .cloned()
            .ok_or(Reject::PeerDead)?;
        validate_session_for_kind(session, kind)
    }

    pub(in crate::handle) fn remote_sessions_for_kind(
        &self,
        peers: &[NodeId],
        kind: u16,
    ) -> SessionTargets {
        let sessions = self.inner.sessions.lock();
        let mut targets = SessionTargets::new();
        for &peer in peers {
            let session = sessions
                .get(&peer)
                .cloned()
                .ok_or(Reject::PeerDead)
                .and_then(|session| validate_session_for_kind(session, kind));
            targets.push(SessionTarget { peer, session });
        }
        targets
    }

    pub(in crate::handle) fn live_delivery_peers(&self, kind: u16) -> NodeTargets {
        let mut peers = NodeTargets::new();
        let has_membership = self.inner.membership.lock().is_some();
        let members = self.inner.members.load();
        if has_membership || !members.is_empty() {
            for peer in members.values().filter(|peer| {
                kind_is_accepted(peer.accepting, peer.task_gates, kind)
                    && capabilities_allow_kind(peer.capabilities, kind)
            }) {
                peers.push(peer.id);
            }
        } else {
            drop(members);
            for session in self.inner.sessions.lock().values() {
                if kind_is_accepted(session.peer_accepting(), session.peer_task_gates(), kind)
                    && capabilities_allow_kind(session.capabilities, kind)
                {
                    peers.push(session.peer);
                }
            }
        }
        peers.sort();
        peers
    }

    fn topic_peers(&self, kind: u16) -> NodeTargets {
        self.live_delivery_peers(kind)
    }

    /// 部分 peer Busy 只记 metric 并返回 Ok：整体 Err 会让调用方按失败重发，
    /// 对已经接纳的本机与其余 peer 造成重复投递。全部失败才是 Busy。
    pub(in crate::handle) fn tell_topic(
        &self,
        topic: TopicId,
        envelope: Envelope,
    ) -> Result<(), Reject> {
        let peers = self.topic_peers(envelope.kind);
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
    }

    pub(in crate::handle) async fn tell_topic_acked(
        &self,
        topic: TopicId,
        envelope: Envelope,
        deadline: Duration,
    ) -> Result<(), AckErr> {
        let peers = self.topic_peers(envelope.kind);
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

    pub(in crate::handle) fn record_tell_result(
        &self,
        dest: &Dest,
        result: Result<(), Reject>,
    ) -> Result<(), Reject> {
        match result {
            Ok(()) => {
                self.inner.metrics.record_tell_ok(dest);
                Ok(())
            }
            Err(Reject::Busy) => {
                self.inner.metrics.record_tell_busy(dest);
                Err(Reject::Busy)
            }
            Err(error) => {
                self.inner.metrics.record_reject(error);
                Err(error)
            }
        }
    }
}

fn validate_session_for_kind(session: Arc<Session>, kind: u16) -> Result<Arc<Session>, Reject> {
    if session.is_closed() {
        return Err(Reject::PeerDead);
    }
    if !kind_is_accepted(session.peer_accepting(), session.peer_task_gates(), kind) {
        return Err(Reject::Busy);
    }
    if let Some(required) = required_capability(kind) {
        if !session.capabilities.contains(required) {
            return Err(Reject::Busy);
        }
    }
    Ok(session)
}

impl FabricHandle {
    pub(in crate::handle) async fn remote_tell_acked(
        &self,
        peer: NodeId,
        envelope: Envelope,
        deadline: Duration,
    ) -> Result<(), AckErr> {
        let id = envelope.id;
        let kind = envelope.kind;
        let dest = envelope.dest.clone();
        let session = match self.remote_session_for_kind(peer, kind) {
            Ok(session) => session,
            Err(error) => {
                let _ = self.record_tell_result(&dest, Err(error));
                return Err(error.into());
            }
        };
        let permit = match session.reserve_app(kind, encoded_envelope_len(&envelope)) {
            Ok(permit) => permit,
            Err(error) => {
                let _ = self.record_tell_result(&dest, Err(error));
                return Err(error.into());
            }
        };
        let receiver = self
            .inner
            .acks
            .insert(peer, session.route_token(), id, deadline)?;
        let parts = EnvelopeParts::plain(envelope).expect("validated acknowledged Tell");
        let sent = permit.enqueue(encode_wire(Frame::Tell(parts)));
        let sent = self.record_tell_result(&dest, sent);
        if let Err(error) = sent {
            let ack_error = AckErr::from(error);
            self.inner.acks.remove(peer, id, ack_error.clone());
            return Err(ack_error);
        }
        receiver.await.unwrap_or(Err(AckErr::Closed))
    }
}
