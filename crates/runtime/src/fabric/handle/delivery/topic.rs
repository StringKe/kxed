use crate::fabric::codec::{encode_wire, Frame};
use crate::fabric::handle::{AckSummary, FabricHandle, NodeTargets, RejectSummary};
use crate::fabric::metrics::Metrics;
use crate::fabric::types::{
    AckError, Dest, Envelope, EnvelopeParts, NodeId, Reject, TopicId, MAX_PAYLOAD, TRACE_LEN,
};
use bytes::Bytes;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl FabricHandle {
    /// 与 `tell(Dest::Topic)` 同一次扇出，另返回没有入队的 peer。部分失败时 `tell` 仍是 Ok，靠反熵修复的调用方据此只向这些 peer 立即修复，而不是等周期全量或波及全部 peer。
    #[doc(hidden)]
    pub fn tell_topic_missed(
        &self,
        topic: TopicId,
        kind: u16,
        payload: Bytes,
    ) -> Result<Vec<NodeId>, Reject> {
        let envelope = self.new_envelope(Dest::Topic(topic.clone()), kind, 0, payload, None);
        self.admit_tell(&envelope)?;
        self.tell_topic(topic, envelope)
    }

    /// 与 `tell(Dest::Topic)` 结果和 metrics 相同，但只在有投递对端或需要走拒绝路径时才调用 `build`：
    /// 单进程的 topic 扇出本来就不发帧，调用方不必为它构造 `payload_len` 字节的整帧。
    #[doc(hidden)]
    pub fn tell_topic_with(
        &self,
        topic: TopicId,
        kind: u16,
        payload_len: usize,
        build: impl FnOnce() -> Result<Bytes, Reject>,
    ) -> Result<(), Reject> {
        self.tell_topic_with_traced(topic, kind, payload_len, build, None)
    }

    pub(in crate::fabric::handle) fn tell_topic_with_traced(
        &self,
        topic: TopicId,
        kind: u16,
        payload_len: usize,
        build: impl FnOnce() -> Result<Bytes, Reject>,
        trace: Option<[u8; TRACE_LEN]>,
    ) -> Result<(), Reject> {
        let admitted = payload_len <= MAX_PAYLOAD
            && topic.0.len() <= crate::fabric::codec::MAX_DEST_LEN
            && !self.inner.closed.load(Ordering::Acquire);
        let peers = admitted.then(|| self.live_delivery_peers(kind));
        if peers.as_ref().is_some_and(|peers| peers.is_empty()) {
            return self.record_tell_result(&Dest::Topic(topic), Ok(()));
        }
        let payload = match build() {
            Ok(payload) => payload,
            Err(error) => return self.record_tell_result(&Dest::Topic(topic), Err(error)),
        };
        let envelope = self.new_envelope(Dest::Topic(topic.clone()), kind, 0, payload, trace);
        self.admit_tell(&envelope)?;
        match peers {
            Some(peers) => self.tell_topic_to(topic, envelope, peers),
            None => {
                let peers = self.live_delivery_peers(envelope.kind);
                self.tell_topic_to(topic, envelope, peers)
            }
        }
        .map(drop)
    }

    /// 与 `tell_tagged(Dest::Topic)` 同一次扇出，另返回入队成功的 peer 数与没入队 peer 的原因：
    /// broadcast 据此区分「没有任何目标接纳」与「部分目标已接纳」。
    #[doc(hidden)]
    pub fn tell_topic_counted(
        &self,
        topic: TopicId,
        kind: u16,
        tag: [u8; 16],
        payload: Bytes,
    ) -> Result<(usize, Option<Reject>), Reject> {
        if tag != [0; 16] && !crate::fabric::types::allows_tell_tag(kind) {
            return self
                .record_tell_result(&Dest::Topic(topic), Err(Reject::NoRoute))
                .map(|()| (0, None));
        }
        let peers = self.live_delivery_peers(kind);
        // 没有活远程进程时不发帧，整帧判定只会把本机已接纳的 broadcast 误报成整体失败。
        if peers.is_empty() {
            return self
                .record_tell_result(&Dest::Topic(topic), Ok(()))
                .map(|()| (0, None));
        }
        let envelope = self.new_envelope(
            Dest::Topic(topic.clone()),
            kind,
            u128::from_le_bytes(tag),
            payload,
            None,
        );
        // 整帧在扇出前被拒时每个活 peer 都漏收，与扇出中途失败一样计入部分投递。
        if let Err(reject) = self.admit_tell(&envelope) {
            self.inner.metrics.record_topic_partial_busy();
            return Err(reject);
        }
        self.tell_topic_to(topic, envelope, peers)
            .map(|told| (told.delivered, told.missed))
    }

    pub(in crate::fabric::handle) fn tell_topic(
        &self,
        topic: TopicId,
        envelope: Envelope,
    ) -> Result<Vec<NodeId>, Reject> {
        let peers = self.live_delivery_peers(envelope.kind);
        self.tell_topic_to(topic, envelope, peers)
            .map(|told| told.failed)
    }

    /// 部分 peer 失败只记 metric 并返回 Ok：整体 Err 会让调用方按失败重发，对已经接纳的本机与其余 peer 造成重复投递。全部失败时按优先级返回真实原因，对端断连计入 `peer_dead` 而不是 Busy。
    fn tell_topic_to(
        &self,
        topic: TopicId,
        envelope: Envelope,
        peers: NodeTargets,
    ) -> Result<TopicTold, Reject> {
        let mut failed = Vec::new();
        let mut failures = RejectSummary::default();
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
                match result {
                    Ok(()) => delivered += 1,
                    Err(error) => {
                        failed.push(target.peer);
                        failures.record(Err(error));
                    }
                }
            }
        }
        if !failed.is_empty() {
            self.inner.metrics.record_topic_partial_busy();
        }
        let missed = failures.failure();
        let result = if delivered == 0 && !failures.is_empty() {
            failures.finish()
        } else {
            Ok(())
        };
        self.record_tell_result(&Dest::Topic(topic), result)
            .map(|()| TopicTold {
                failed,
                delivered,
                missed,
            })
    }

    pub(in crate::fabric::handle) async fn tell_topic_acked(
        &self,
        topic: TopicId,
        envelope: Envelope,
        deadline: Duration,
    ) -> Result<(), AckError> {
        let peers = self.live_delivery_peers(envelope.kind);
        let id = envelope.id;
        let mut unsent = AckSummary::default();
        let mut acked = AckSummary::default();
        let mut receivers = Vec::with_capacity(peers.len());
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
                        unsent.record(Err(error.into()));
                        continue;
                    }
                };
                let len = frame.as_ref().expect("topic frame is available").len();
                let permit = match session.reserve_app(kind, len) {
                    Ok(permit) => permit,
                    Err(error) => {
                        unsent.record(Err(error.into()));
                        continue;
                    }
                };
                let route = session.route_token();
                let receiver = match self.inner.acks.register(peer, route, id, deadline) {
                    Ok(receiver) => receiver,
                    Err(error) => {
                        unsent.record(Err(error));
                        continue;
                    }
                };
                let outbound = if targets.peek().is_none() {
                    frame.take().expect("topic frame is available")
                } else {
                    frame.as_ref().expect("topic frame is available").clone()
                };
                match permit.enqueue(outbound) {
                    Ok(()) => receivers.push(receiver),
                    Err(error) => {
                        self.inner.acks.remove(peer, id, error.into());
                        unsent.record(Err(error.into()));
                    }
                }
            }
        }
        for receiver in receivers {
            acked.record(receiver.await);
        }
        topic_acked_outcome(&self.inner.metrics, &Dest::Topic(topic), unsent, acked)
    }
}

/// 一次 topic 扇出：没入队的 peer、入队成功的 peer 数与没入队 peer 里优先级最高的原因。
struct TopicTold {
    failed: Vec<NodeId>,
    delivered: usize,
    missed: Option<Reject>,
}

/// 与 `tell_topic` 同一口径：任一 peer ack 成功即 Ok，其余失败只计 partial_busy，全部失败按聚合原因计数；
/// 整体 Err 会让调用方按 never-delivered 重发，对已接纳的 peer 重复投递。
/// 没有 peer 成功时，帧已交出的结局优先于发送前拒绝，不把可能已执行的投递报成从未送达。
fn topic_acked_outcome(
    metrics: &Metrics,
    dest: &Dest,
    unsent: AckSummary,
    acked: AckSummary,
) -> Result<(), AckError> {
    if unsent.failed() || acked.failed() {
        metrics.record_topic_partial_busy();
    }
    let outcome = if acked.succeeded() {
        Ok(())
    } else if !acked.is_empty() {
        acked.finish()
    } else if !unsent.is_empty() {
        unsent.finish()
    } else {
        Ok(())
    };
    match &outcome {
        Ok(()) => metrics.record_tell_ok(dest),
        Err(AckError::Closed) => metrics.record_reject(Reject::Closed),
        Err(AckError::PeerDead) => metrics.record_reject(Reject::PeerDead),
        Err(AckError::NoRoute) => metrics.record_reject(Reject::NoRoute),
        Err(AckError::TooLarge) => metrics.record_reject(Reject::TooLarge),
        Err(_) => metrics.record_tell_busy(dest),
    }
    outcome
}
