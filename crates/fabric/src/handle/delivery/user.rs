use crate::handle::*;

struct UserRoutes {
    convergence: bool,
    local: bool,
    peers: NodeTargets,
}

impl UserRoutes {
    fn peers(&self) -> &[NodeId] {
        self.peers.as_slice()
    }
}

impl FabricHandle {
    fn user_routes(&self, uid: &Uid, kind: u16) -> UserRoutes {
        let Some(owner) = self.inner.presence.get(uid) else {
            // 没有 canonical route 时退化成对全部活成员各发一帧，扇出从 1 变 N-1；
            // 这个放大窗口只有计数器能看见，否则容量规划会按 1 帧/推送估算。
            // 离线用户会让它变成稳态，所以同一 uid 在窗口内的扇出次数受限。
            let peers = if self.inner.user_fanout.allow_fanout(uid) {
                self.inner
                    .metrics
                    .user_convergence_fanout
                    .fetch_add(1, Ordering::Relaxed);
                self.live_delivery_peers(kind)
            } else {
                self.inner
                    .metrics
                    .user_convergence_suppressed
                    .fetch_add(1, Ordering::Relaxed);
                NodeTargets::new()
            };
            return UserRoutes {
                convergence: true,
                local: capabilities_allow_kind(self.inner.capabilities, kind),
                peers,
            };
        };
        let mut peers = NodeTargets::new();
        if owner.node != self.inner.local_id {
            peers.push(owner.node);
        }
        UserRoutes {
            convergence: false,
            local: owner.node == self.inner.local_id
                && capabilities_allow_kind(self.inner.capabilities, kind),
            peers,
        }
    }

    fn local_user_push(&self, uid: &Uid, envelope: &Envelope) -> Result<(), Reject> {
        let hook = self.inner.local_push.get().ok_or(Reject::NoRoute)?;
        hook(uid, envelope.kind, envelope.corr, envelope.payload.clone())
    }

    pub(in crate::handle) fn tell_user(&self, uid: Uid, envelope: Envelope) -> Result<(), Reject> {
        let routes = self.user_routes(&uid, envelope.kind);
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
        let result = deliveries.finish();
        self.record_tell_result(&Dest::User(uid), result)
    }

    pub(in crate::handle) async fn tell_user_acked(
        &self,
        uid: Uid,
        envelope: Envelope,
        deadline: Duration,
    ) -> Result<(), AckErr> {
        let routes = self.user_routes(&uid, envelope.kind);
        let _acked_fanout = if routes.convergence && !routes.peers().is_empty() {
            let Some(lease) = self.inner.user_fanout.try_acked() else {
                self.inner
                    .metrics
                    .user_convergence_acked_full
                    .fetch_add(1, Ordering::Relaxed);
                self.inner.metrics.record_tell_busy(&Dest::User(uid));
                return Err(AckErr::Overloaded);
            };
            Some(lease)
        } else {
            None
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
            if final_results.is_empty() {
                self.inner.metrics.record_reject(Reject::NoRoute);
            }
        } else {
            let _ = self.record_tell_result(&Dest::User(uid), enqueue_results.finish());
        }
        for (_, receiver) in receivers {
            final_results.record(receiver.await);
        }
        // 收敛扇出里非 owner 按 admission 回 NoRoute，只有 owner 会 ack 成功；
        // 此时报 Err 会让调用方按 never-delivered 重发，owner 收到两次。
        if routes.convergence && final_results.succeeded() {
            return Ok(());
        }
        final_results.finish()
    }
}
