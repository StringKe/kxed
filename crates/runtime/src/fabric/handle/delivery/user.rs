use crate::fabric::budget::LeasePermit;
use crate::fabric::codec::{encode_wire, Frame};
use crate::fabric::handle::{
    capabilities_allow_kind, AckSummary, FabricHandle, NodeTargets, RejectSummary,
};
use crate::fabric::types::{AckError, Dest, Envelope, EnvelopeParts, NodeId, Reject, Uid};
use std::sync::atomic::Ordering;
use std::time::Duration;

struct UserRoutes {
    convergence: bool,
    local: bool,
    peers: NodeTargets,
    /// 没有任何候选给出结果时的结局；`None` 即 NoRoute。
    unreached: Option<Reject>,
    _acked_fanout: Option<LeasePermit>,
}

impl UserRoutes {
    fn peers(&self) -> &[NodeId] {
        self.peers.as_slice()
    }
}

impl FabricHandle {
    /// `acked` 时收敛扇出要占 acked 在途额度，额度满返回 None。
    fn user_routes(&self, uid: &Uid, kind: u16, acked: bool) -> Option<UserRoutes> {
        let Some(owner) = self.inner.presence.get(uid) else {
            // 没有 canonical route 时退化成对全部活成员各发一帧，扇出从 1 变 N-1；
            // 这个放大窗口只有计数器能看见，否则容量规划会按 1 帧/推送估算。
            // 离线用户会让它变成稳态，所以同一 uid 在窗口内的扇出次数受限。
            let mut live = None;
            let mut acked_fanout = None;
            if acked {
                // 额度须先于 uid 窗口计次：Overloaded 的重试若也计次，几次后就被短路成 NoRoute。
                let peers = self.live_delivery_peers(kind);
                if !peers.is_empty() {
                    acked_fanout = Some(self.inner.user_fanout.try_acked()?);
                }
                live = Some(peers);
            }
            // 没有任何成员时本机就是唯一候选，本机没有连接即确定 NoRoute，不进扇出窗口计次。
            let solo = self.inner.members.load().is_empty();
            let (peers, unreached) = if solo {
                (NodeTargets::new(), None)
            } else if self.inner.user_fanout.allow_fanout(uid) {
                self.inner
                    .metrics
                    .user_convergence_fanout
                    .fetch_add(1, Ordering::Relaxed);
                let peers = live.unwrap_or_else(|| self.live_delivery_peers(kind));
                // 有成员却没有可投递候选（session 未建好、对端在 drain）说明 owner 暂时不可达，不是用户不在。
                let unreachable = peers.is_empty().then_some(Reject::Busy);
                (peers, unreachable)
            } else {
                self.inner
                    .metrics
                    .user_convergence_suppressions
                    .fetch_add(1, Ordering::Relaxed);
                acked_fanout = None;
                let confirmed = self.inner.presence.no_route_confirmations().confirmed(uid);
                let unreached = if confirmed {
                    Reject::NoRoute
                } else {
                    Reject::Busy
                };
                (NodeTargets::new(), Some(unreached))
            };
            return Some(UserRoutes {
                convergence: true,
                local: capabilities_allow_kind(self.inner.capabilities, kind),
                peers,
                unreached,
                _acked_fanout: acked_fanout,
            });
        };
        let mut peers = NodeTargets::new();
        if owner.node != self.inner.local_id {
            peers.push(owner.node);
        }
        Some(UserRoutes {
            convergence: false,
            local: owner.node == self.inner.local_id
                && capabilities_allow_kind(self.inner.capabilities, kind),
            peers,
            unreached: None,
            _acked_fanout: None,
        })
    }

    fn local_user_push(&self, uid: &Uid, envelope: &Envelope) -> Result<(), Reject> {
        let hook = self.inner.local_push.get().ok_or(Reject::NoRoute)?;
        hook(uid, envelope.kind, envelope.corr, envelope.payload.clone())
    }

    pub(in crate::fabric::handle) fn tell_user(
        &self,
        uid: Uid,
        envelope: Envelope,
    ) -> Result<(), Reject> {
        let routes = self
            .user_routes(&uid, envelope.kind, false)
            .expect("unacked user routes take no acked fanout quota");
        let mut deliveries = RejectSummary::default();
        if routes.local {
            let local = self.local_user_push(&uid, &envelope);
            if !routes.convergence || local != Err(Reject::NoRoute) {
                deliveries.record(local);
            }
        }
        if !routes.peers().is_empty() {
            let kind = envelope.kind;
            let targets = self.remote_sessions_for_kind(routes.peers(), kind);
            let mut targets = targets.into_iter().peekable();
            let parts = EnvelopeParts::plain(envelope).expect("validated user Tell");
            let mut frame = Some(encode_wire(Frame::Tell(parts)));
            while let Some(target) = targets.next() {
                let outbound = if targets.peek().is_none() {
                    frame.take().expect("user frame is available")
                } else {
                    frame.as_ref().expect("user frame is available").clone()
                };
                deliveries.record(
                    target
                        .session
                        .and_then(|session| session.enqueue_wire(kind, outbound)),
                );
            }
        }
        // 收敛扇出里只有 owner 会接纳，其余候选的拒绝不代表推送失败。
        let result = match routes.unreached {
            Some(error) if deliveries.is_empty() => Err(error),
            _ if routes.convergence && deliveries.succeeded() => Ok(()),
            _ => deliveries.finish(),
        };
        self.record_tell_result(&Dest::User(uid), result)
    }

    pub(in crate::fabric::handle) async fn tell_user_acked(
        &self,
        uid: Uid,
        envelope: Envelope,
        deadline: Duration,
    ) -> Result<(), AckError> {
        let Some(routes) = self.user_routes(&uid, envelope.kind, true) else {
            self.inner
                .metrics
                .user_convergence_acked_full
                .fetch_add(1, Ordering::Relaxed);
            self.inner.metrics.record_tell_busy(&Dest::User(uid));
            return Err(AckError::Overloaded);
        };
        let mut enqueue_results = RejectSummary::default();
        let mut final_results = AckSummary::default();
        let mut receivers = Vec::with_capacity(routes.peers().len());
        if routes.local {
            let local = self.local_user_push(&uid, &envelope);
            if !routes.convergence || local != Err(Reject::NoRoute) {
                enqueue_results.record(local);
                final_results.record(local.map_err(Into::into));
            }
        }
        if !routes.peers().is_empty() {
            let id = envelope.id;
            let kind = envelope.kind;
            let targets = self.remote_sessions_for_kind(routes.peers(), kind);
            let mut targets = targets.into_iter().peekable();
            let parts = EnvelopeParts::plain(envelope).expect("validated user Tell");
            let mut frame = Some(encode_wire(Frame::Tell(parts)));
            while let Some(target) = targets.next() {
                let peer = target.peer;
                let session = match target.session {
                    Ok(session) => session,
                    Err(error) => {
                        enqueue_results.record(Err(error));
                        final_results.record(Err(error.into()));
                        continue;
                    }
                };
                let permit = match session
                    .reserve_app(kind, frame.as_ref().expect("user frame is available").len())
                {
                    Ok(permit) => permit,
                    Err(error) => {
                        enqueue_results.record(Err(error));
                        final_results.record(Err(error.into()));
                        continue;
                    }
                };
                let receiver =
                    match self
                        .inner
                        .acks
                        .register(peer, session.route_token(), id, deadline)
                    {
                        Ok(receiver) => receiver,
                        Err(error) => {
                            enqueue_results.record(Err(Reject::Busy));
                            final_results.record(Err(error));
                            continue;
                        }
                    };
                let outbound = if targets.peek().is_none() {
                    frame.take().expect("user frame is available")
                } else {
                    frame.as_ref().expect("user frame is available").clone()
                };
                match permit.enqueue(outbound) {
                    Ok(()) => {
                        enqueue_results.record(Ok(()));
                        receivers.push((peer, receiver));
                    }
                    Err(error) => {
                        self.inner.acks.remove(peer, id, error.into());
                        enqueue_results.record(Err(error));
                        final_results.record(Err(error.into()));
                    }
                }
            }
        }

        if enqueue_results.is_empty() {
            let error = routes.unreached.unwrap_or(Reject::NoRoute);
            let _ = self.record_tell_result(&Dest::User(uid), Err(error));
            return Err(error.into());
        }
        let _ = self.record_tell_result(&Dest::User(uid.clone()), enqueue_results.finish());
        for (_, receiver) in receivers {
            final_results.record(receiver.await);
        }
        // 收敛扇出里非 owner 按 admission 回 NoRoute，只有 owner 会 ack 成功；
        // 此时报 Err 会让调用方按 never-delivered 重发，owner 收到两次。
        if routes.convergence && final_results.succeeded() {
            return Ok(());
        }
        let result = final_results.finish();
        if routes.convergence && !routes.peers().is_empty() && result == Err(AckError::NoRoute) {
            self.inner.presence.no_route_confirmations().record(&uid);
        }
        result
    }
}
