use super::*;

mod members;

use members::has_current_session;
pub(super) use members::update_members;

pub(super) async fn mesh_loop(handle: FabricHandle, membership: Arc<Membership>) {
    let mut interval = tokio::time::interval(Duration::from_millis(100));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut membership_tick = 0u64;
    let mut gossip_cursor = 0usize;
    let mut introduced = HashMap::new();
    let bootstrap_started = std::time::Instant::now();
    loop {
        tokio::select! {
            _ = interval.tick() => {}
            _ = handle.inner.close_notify.notified() => return,
        }
        let bootstrap = bootstrap_started.elapsed() < Duration::from_secs(3);
        let observed = membership.live_peers();
        update_members(&handle, &observed);
        let peers = handle.inner.members.load_full();
        introduced.retain(|node, _| peers.contains_key(node));
        for peer in peers.values() {
            if introduced.insert(peer.id, peer.generation) != Some(peer.generation) {
                if let Err(error) = membership.gossip(peer.gossip_addr).await {
                    tracing::error!(peer = %peer.id, error = %error, "fabric gossip failed");
                    return;
                }
            }
        }
        membership_tick = membership_tick.wrapping_add(1);
        let gossip_ticks = if bootstrap { 1 } else { 5 };
        if membership_tick.is_multiple_of(gossip_ticks) {
            let peer = peers.values().nth(gossip_cursor % peers.len().max(1));
            if let Some(peer) = peer {
                gossip_cursor = gossip_cursor.wrapping_add(1);
                if let Err(error) = membership.gossip(peer.gossip_addr).await {
                    tracing::error!(peer = %peer.id, error = %error, "fabric gossip failed");
                    return;
                }
            }
        }
        membership
            .set_kv("queue_depth", &handle.queue_depth().to_string())
            .await;
        membership
            .set_kv("conn_count", &handle.connection_count().to_string())
            .await;
        membership
            .set_kv("accepting", &handle.is_accepting().to_string())
            .await;
        membership
            .set_kv(
                "task_gates",
                &crate::membership::task_gate_gossip_value(handle.task_admission_gates()),
            )
            .await;
        membership
            .set_kv("resident_hosting", &handle.resident_hosting().to_string())
            .await;
        membership
            .set_kv(
                "placement_view",
                &crate::membership::placement_view_gossip_value(handle.local_projection_digest()),
            )
            .await;

        for peer in peers.values() {
            if handle.inner.local_id >= peer.id
                || !peer_is_current_and_allowed(
                    &handle.inner,
                    PeerHello {
                        node: peer.id,
                        generation: peer.generation,
                        capabilities: peer.capabilities,
                        task_gates: peer.task_gates,
                    },
                )
                || has_current_session(&handle.inner, peer)
            {
                continue;
            }
            if !handle.inner.dialing.lock().insert(peer.id) {
                continue;
            }
            let dial_handle = handle.clone();
            let peer_id = peer.id;
            let peer = peer.clone();
            let task = async move {
                if let Err(error) = dial_peer(&dial_handle, peer).await {
                    tracing::debug!(peer = %peer_id, error = %error, "Fabric outbound dial failed");
                }
                dial_handle.inner.dialing.lock().remove(&peer_id);
            };
            if !register_task(&handle.inner, TaskKind::Work, "outbound-dial", task) {
                handle.inner.dialing.lock().remove(&peer_id);
            }
        }
    }
}

pub(super) fn install_session(inner: &Arc<Inner>, session: Arc<Session>) -> bool {
    let route_token = inner.next_session_route.fetch_add(1, Ordering::Relaxed);
    session.set_route_tracking(route_token, session_close_hook(inner));
    let _routing_update = inner.routing_update.lock();
    let members = inner.members.load();
    let peer_accepting = members.get(&session.peer).and_then(|peer| {
        (peer.generation == session.generation && peer.capabilities == session.capabilities)
            .then_some(peer.accepting)
    });
    let Some(peer_accepting) = peer_accepting else {
        drop(_routing_update);
        retire_session(inner, session);
        return false;
    };
    session.set_peer_accepting(peer_accepting);
    if let Some(peer) = members.get(&session.peer) {
        session.set_peer_task_gates(peer.task_gates);
    }
    let (accepted, previous) = {
        let mut sessions = inner.sessions.lock();
        let stale_or_duplicate = sessions.get(&session.peer).is_some_and(|current| {
            !current.is_closed() && current.generation >= session.generation
        });
        let over_capacity =
            sessions.len() >= MAX_NODES - 1 && !sessions.contains_key(&session.peer);
        if inner.closed.load(Ordering::Acquire) || stale_or_duplicate || over_capacity {
            (false, None)
        } else {
            let previous = sessions.insert(session.peer, session.clone());
            inner
                .metrics
                .sessions
                .store(sessions.len() as u64, Ordering::Relaxed);
            (true, previous)
        }
    };
    if accepted {
        let members = inner.members.load();
        let sessions = inner.sessions.lock();
        inner
            .remote_task_route
            .store(best_remote_task(&members.peers, &sessions));
    }
    drop(_routing_update);
    if !accepted {
        retire_session(inner, session);
        return false;
    }
    if let Some(previous) = previous {
        retire_session(inner, previous);
    }
    tracing::info!(
        peer = %session.peer,
        generation = session.generation,
        capabilities = %session.capabilities,
        "Fabric session running"
    );
    true
}

pub(super) async fn dial_peer(handle: &FabricHandle, peer: LivePeer) -> std::io::Result<()> {
    if has_current_session(&handle.inner, &peer) {
        return Ok(());
    }
    #[cfg(test)]
    handle.inner.dial_attempts.fetch_add(1, Ordering::Relaxed);
    let mut stream =
        tokio::time::timeout(Duration::from_secs(1), TcpStream::connect(peer.fabric_addr))
            .await
            .map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "Fabric dial timeout")
            })??;
    let hello = tokio::time::timeout(
        Duration::from_secs(2),
        exchange_hello(
            &mut stream,
            local_hello(&handle.inner),
            handle.inner.auth_key.as_ref(),
            HandshakeRole::Initiator,
        ),
    )
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Fabric hello timeout"))?;
    let remote = match hello {
        Ok(remote) => remote,
        Err(error) => {
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                handle
                    .inner
                    .metrics
                    .auth_reject
                    .fetch_add(1, Ordering::Relaxed);
                tracing::warn!(
                    peer = %peer.id,
                    addr = %peer.fabric_addr,
                    error = %error,
                    "Fabric outbound handshake rejected"
                );
            }
            return Err(error);
        }
    };
    if remote.node != peer.id
        || remote.generation != peer.generation
        || remote.capabilities != peer.capabilities
        || !peer_is_current_and_allowed(&handle.inner, remote)
    {
        tracing::warn!(peer = %peer.id, addr = %peer.fabric_addr, "dialed unknown or stale Fabric peer");
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "unknown or stale Fabric peer",
        ));
    }
    let session = Session::start(
        remote,
        stream,
        handle.inner.handler.clone(),
        session_accepting(&handle.inner),
        handle.inner.inbound.clone(),
        handle.inner.asks.clone(),
        handle.inner.acks.clone(),
        handle.inner.metrics.clone(),
        handle.inner.ask_handlers.clone(),
        session_failure_hook(&handle.inner),
    );
    install_session(&handle.inner, session);
    Ok(())
}
