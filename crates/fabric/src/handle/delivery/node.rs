use crate::budget::Budgeted;
use crate::codec::{
    encode_wire, encoded_envelope_len, encoded_envelope_parts_len, validate_envelope, Frame,
};
use crate::handle::{
    capabilities_allow_kind, kind_is_accepted, required_capability, FabricHandle, LocalMsg,
    NodeTargets, SessionTarget, SessionTargets,
};
use crate::session::Session;
use crate::types::{
    AckErr, Dest, Envelope, EnvelopeParts, InboundMode, NodeId, Reject, MAX_PAYLOAD,
};
use flume::TrySendError;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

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

    pub(in crate::handle) fn admit_tell(&self, envelope: &Envelope) -> Result<(), Reject> {
        let reject = if self.envelope_too_large(envelope) {
            Reject::TooLarge
        } else if self.inner.closed.load(Ordering::Acquire) {
            Reject::Closed
        } else {
            return Ok(());
        };
        self.inner.metrics.record_reject(reject);
        Err(reject)
    }

    /// admission 是业务回调，panic 与远端入站一样只丢这一帧，不传到发送方；返回 `None` 表示它 panic 了。
    pub(in crate::handle) fn admit_local(
        &self,
        mode: InboundMode,
        parts: &mut EnvelopeParts,
    ) -> Option<Result<(), Reject>> {
        let admitted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.inner.handler.admit_envelope_parts(mode, parts)
        }));
        if admitted.is_err() {
            self.inner
                .metrics
                .record_inbound_drop(crate::metrics::InboundDrop::Panic);
            if self.inner.metrics.warn_permit(parts.kind) {
                tracing::error!(kind = parts.kind, "fabric local admission panicked");
            }
        }
        admitted.ok()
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
        let Some(lease) = self.inner.inbound.try_enter(parts.kind) else {
            return self.record_tell_result(&dest, Err(Reject::Closed));
        };
        let result = self
            .admit_local(InboundMode::LocalTell, &mut parts)
            .unwrap_or(Err(Reject::NoRoute))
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
            // 本机没声明形状时不可能有不符项，不为此多取一次 sessions 锁。
            let shaped = (!self.inner.wire_shapes.is_empty()).then(|| self.inner.sessions.lock());
            let shape_matches = |peer: NodeId| {
                shaped.as_ref().is_none_or(|sessions| {
                    sessions
                        .get(&peer)
                        .is_none_or(|session| !session.shape_mismatched(u64::from(kind)))
                })
            };
            for peer in members.values().filter(|peer| {
                kind_is_accepted(peer.accepting, peer.task_gates, kind)
                    && capabilities_allow_kind(peer.capabilities, kind)
                    && shape_matches(peer.id)
            }) {
                peers.push(peer.id);
            }
        } else {
            drop(members);
            for session in self.inner.sessions.lock().values() {
                if kind_is_accepted(session.peer_accepting(), session.peer_task_gates(), kind)
                    && capabilities_allow_kind(session.capabilities, kind)
                    && !session.shape_mismatched(u64::from(kind))
                {
                    peers.push(session.peer);
                }
            }
        }
        peers.sort();
        peers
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
    if session.shape_refuses(kind) {
        return Err(Reject::NoRoute);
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
        let receiver = match self
            .inner
            .acks
            .register(peer, session.route_token(), id, deadline)
        {
            Ok(receiver) => receiver,
            Err(error) => {
                self.inner.metrics.record_tell_busy(&dest);
                return Err(error);
            }
        };
        let parts = EnvelopeParts::plain(envelope).expect("validated acknowledged Tell");
        let sent = permit.enqueue(encode_wire(Frame::Tell(parts)));
        let sent = self.record_tell_result(&dest, sent);
        if let Err(error) = sent {
            let ack_error = AckErr::from(error);
            self.inner.acks.remove(peer, id, ack_error.clone());
            return Err(ack_error);
        }
        receiver.await
    }
}
