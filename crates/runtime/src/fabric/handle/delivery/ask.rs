use crate::fabric::ask_table::{AskOwner, AskTable};
use crate::fabric::budget::Budgeted;
use crate::fabric::codec::{encode_wire, encoded_envelope_parts_len, Frame};
use crate::fabric::handle::{
    capabilities_allow_kind, kind_is_accepted, FabricHandle, LocalMsg, MembershipProjection,
};
use crate::fabric::session::PeerSession;
use crate::fabric::types::{
    AskError, Dest, Envelope, EnvelopeParts, InboundMode, NodeId, ProcessCapabilities, Reject,
    ReplyParts, HANDLER_PANIC_PAYLOAD, MAX_NODES, TRACE_LEN,
};
use crate::fabric::TaskAdmissionGates;
use bytes::Bytes;
use flume::TrySendError;
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

impl FabricHandle {
    pub(in crate::fabric::handle) async fn ask_inner(
        &self,
        dest: Dest,
        kind: u16,
        payload: Bytes,
        deadline: Duration,
        trace: Option<[u8; TRACE_LEN]>,
    ) -> Result<Bytes, AskError> {
        plain_reply(
            self.ask_parts_inner(dest, kind, Bytes::new(), payload, deadline, trace)
                .await,
        )
    }

    /// 按 reason 统计本机发出的 ask 被拒：发送前的准入失败与对端回来的 Reject 走同一处，session 级 Busy 与表满 Overloaded 因此都可见。
    pub(in crate::fabric::handle) async fn ask_parts_inner(
        &self,
        dest: Dest,
        kind: u16,
        metadata: Bytes,
        payload: Bytes,
        deadline: Duration,
        trace: Option<[u8; TRACE_LEN]>,
    ) -> Result<ReplyParts, AskError> {
        let result = self
            .ask_parts_uncounted(dest, kind, metadata, payload, deadline, trace)
            .await;
        if let Err(error) = &result {
            self.inner.metrics.record_ask_reject(error);
        }
        result
    }

    async fn ask_parts_uncounted(
        &self,
        dest: Dest,
        kind: u16,
        metadata: Bytes,
        payload: Bytes,
        deadline: Duration,
        trace: Option<[u8; TRACE_LEN]>,
    ) -> Result<ReplyParts, AskError> {
        let local = matches!(dest, Dest::Local)
            || matches!(dest, Dest::Node(node) if node == self.inner.local_id);
        if deadline.is_zero() {
            return Err(AskError::Timeout);
        }
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(AskError::Closed);
        }
        if local
            && (!capabilities_allow_kind(self.inner.capabilities, kind)
                || !kind_is_accepted(self.is_accepting(), self.task_admission_gates(), kind))
        {
            return Err(AskError::Busy);
        }
        let corr = self.next_id();
        let peer = if local {
            None
        } else if let Dest::Node(peer) = dest {
            Some(peer)
        } else {
            return Err(AskError::NoRoute);
        };
        let remote_session = peer
            .map(|peer| self.remote_session_for_kind(peer, kind))
            .transpose()
            .map_err(AskError::from)?;
        let envelope = Envelope {
            id: corr,
            corr,
            kind,
            dest: if local { Dest::Local } else { dest },
            payload,
            want_ack: false,
            trace,
            source: local.then_some(self.inner.local_id),
            source_generation: local.then_some(self.inner.generation),
            route_applied: false,
        };
        let mut parts = EnvelopeParts::segmented(envelope, metadata).map_err(AskError::from)?;
        let remote_permit = remote_session
            .as_ref()
            .map(|session| session.reserve_ask(kind, encoded_envelope_parts_len(&parts)))
            .transpose()
            .map_err(AskError::from)?;
        let owner = match (peer, remote_session.as_ref()) {
            (Some(peer), Some(session)) => AskOwner::Session {
                peer,
                route: session.route_token(),
            },
            _ => AskOwner::Local,
        };
        let receiver = PendingAsk::new(
            self.inner.asks.clone(),
            corr,
            self.inner.asks.insert(corr, owner, deadline)?,
            remote_session.clone(),
        );
        let send_result = if let Some(permit) = remote_permit {
            permit.enqueue(encode_wire(Frame::Ask(parts)))
        } else {
            let Some(lease) = self.inner.inbound.try_enter(kind) else {
                self.inner.asks.complete(corr, Err(AskError::Closed));
                return receiver.await.unwrap_or(Err(AskError::Closed));
            };
            let Some(admitted) = self.admit_local(InboundMode::LocalAsk, &mut parts) else {
                let panicked = AskError::Handler(Bytes::from_static(HANDLER_PANIC_PAYLOAD));
                self.inner.asks.complete(corr, Err(panicked));
                return receiver.await.unwrap_or(Err(AskError::Closed));
            };
            admitted.and_then(|()| {
                let bytes = self
                    .inner
                    .local_budget
                    .try_acquire(encoded_envelope_parts_len(&parts))
                    .ok_or(Reject::Busy)?;
                self.inner
                    .local_tx
                    .try_send(Budgeted::new(LocalMsg::Ask(parts, lease), bytes))
                    .map_err(|error| match error {
                        TrySendError::Full(_) => Reject::Busy,
                        TrySendError::Disconnected(_) => Reject::Closed,
                    })
            })
        };
        if let Err(error) = send_result {
            self.inner.asks.complete(corr, Err(error.into()));
            // 帧没交给传输层：并发 close 抢先写入的 Interrupted 不能覆盖 never-delivered 语义。
            receiver.settled_unsent();
            return Err(error.into());
        }
        receiver.await.unwrap_or(Err(AskError::Closed))
    }

    pub(in crate::fabric::handle) fn with_eligible<R>(
        &self,
        required: ProcessCapabilities,
        select: impl FnOnce(&[NodeId]) -> R,
    ) -> R {
        self.with_eligible_in(&self.inner.members.load(), required, &[], select)
    }

    /// `excluded` 升序；本机与对端同样按它剔除。
    pub(in crate::fabric::handle) fn with_eligible_in<R>(
        &self,
        members: &MembershipProjection,
        required: ProcessCapabilities,
        excluded: &[NodeId],
        select: impl FnOnce(&[NodeId]) -> R,
    ) -> R {
        let local = self.inner.local_id;
        let mut local_pending = self.is_accepting()
            && self
                .task_admission_gates()
                .contains(TaskAdmissionGates::EXTERNAL_ROOT)
            && self.inner.capabilities.contains(required)
            && (required != ProcessCapabilities::TASK_EXECUTION || self.is_work_intake_open())
            && excluded.binary_search(&local).is_err();
        let mut nodes = [NodeId(0); MAX_NODES];
        let mut len = 0;
        for node in members.eligible(required).iter().copied() {
            if local_pending && node > local {
                nodes[len] = local;
                len += 1;
                local_pending = false;
            }
            if excluded.binary_search(&node).is_err() {
                nodes[len] = node;
                len += 1;
            }
        }
        if local_pending {
            nodes[len] = local;
            len += 1;
        }
        select(&nodes[..len])
    }

    pub(in crate::fabric::handle) fn eligible_nodes(
        &self,
        required: ProcessCapabilities,
    ) -> Vec<NodeId> {
        self.with_eligible(required, <[NodeId]>::to_vec)
    }
}

struct PendingAsk {
    table: Arc<AskTable>,
    corr: u128,
    receiver: tokio::sync::oneshot::Receiver<Result<ReplyParts, AskError>>,
    remote_session: Option<Arc<PeerSession>>,
    finished: bool,
    resolved: bool,
}

impl PendingAsk {
    fn new(
        table: Arc<AskTable>,
        corr: u128,
        receiver: tokio::sync::oneshot::Receiver<Result<ReplyParts, AskError>>,
        remote_session: Option<Arc<PeerSession>>,
    ) -> Self {
        Self {
            table,
            corr,
            receiver,
            remote_session,
            finished: false,
            resolved: false,
        }
    }

    /// 槽位已由 `complete` 或 session 关闭移除，对端也从未收到 Ask，不需要 CancelAsk。
    fn settled_unsent(mut self) {
        self.resolved = true;
        self.finished = true;
    }
}

impl Future for PendingAsk {
    type Output = Result<Result<ReplyParts, AskError>, tokio::sync::oneshot::error::RecvError>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let result = std::pin::Pin::new(&mut self.receiver).poll(context);
        if let std::task::Poll::Ready(ref output) = result {
            self.resolved = true;
            self.finished = !matches!(output, Ok(Err(AskError::Timeout)));
        }
        result
    }
}

fn plain_reply(result: Result<ReplyParts, AskError>) -> Result<Bytes, AskError> {
    match result {
        Ok(parts) if parts.metadata().is_empty() => Ok(parts.into_parts().1),
        Ok(_) => Err(AskError::TooLarge),
        Err(error) => Err(error),
    }
}

impl Drop for PendingAsk {
    fn drop(&mut self) {
        // 表项总是先移除再结算，receiver 已就绪说明槽位已经不在表里。
        if !self.resolved {
            self.table.cancel(self.corr);
        }
        if !self.finished {
            if let Some(session) = &self.remote_session {
                session.queue_ask_cancel(self.corr);
            }
        }
    }
}
