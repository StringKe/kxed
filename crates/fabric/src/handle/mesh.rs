use super::*;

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
                let _ = dial_peer(&dial_handle, peer).await;
                dial_handle.inner.dialing.lock().remove(&peer_id);
            };
            if !register_task(&handle.inner, TaskKind::Work, "outbound-dial", task) {
                handle.inner.dialing.lock().remove(&peer_id);
            }
        }
    }
}

pub(super) fn update_members(handle: &FabricHandle, observed: &LivePeerSnapshot) {
    let peers = &observed.peers;
    let next = Arc::new(MembershipProjection::from_peers(
        allowed_peers(handle.inner.local_id, peers)
            .into_iter()
            .map(|peer| (peer.id, peer))
            .collect(),
    ));
    handle
        .inner
        .metrics
        .live_nodes
        .store(observed.observed_nodes as u64, Ordering::Relaxed);
    let observed_nodes = observed.observed_nodes;
    let over_capacity = observed_nodes > MAX_NODES;
    let was_over_capacity = handle
        .inner
        .over_capacity
        .swap(over_capacity, Ordering::AcqRel);
    if over_capacity && !was_over_capacity {
        tracing::error!(
            nodes = observed_nodes,
            max = MAX_NODES,
            "Fabric node limit exceeded"
        );
    } else if !over_capacity && was_over_capacity {
        tracing::info!(
            nodes = observed_nodes,
            "Fabric node count returned within limit"
        );
    }

    let (previous, retired) = {
        let _routing_update = handle.inner.routing_update.lock();
        {
            let sessions = handle.inner.sessions.lock();
            for (node, session) in sessions.iter() {
                let current = next.get(node).filter(|peer| {
                    peer.generation == session.generation
                        && peer.capabilities == session.capabilities
                });
                if current.is_none_or(|peer| !peer.accepting) {
                    session.set_peer_accepting(false);
                }
                if let Some(peer) = current {
                    session.set_peer_task_gates(peer.task_gates);
                }
                if current.is_none() {
                    session.close_outbound();
                }
            }
        }
        let previous = handle.inner.members.swap(next.clone());
        let (retired, remote_task_route) = {
            let mut sessions = handle.inner.sessions.lock();
            let stale: Vec<_> = sessions
                .iter()
                .filter_map(|(node, session)| {
                    (session.is_closed()
                        || next
                            .get(node)
                            .filter(|peer| {
                                peer.generation == session.generation
                                    && peer.capabilities == session.capabilities
                            })
                            .is_none())
                    .then_some(*node)
                })
                .collect();
            let retired: Vec<_> = stale
                .into_iter()
                .filter_map(|node| sessions.remove(&node))
                .collect();
            for (node, session) in sessions.iter() {
                if let Some(peer) = next.get(node) {
                    session.set_peer_accepting(peer.accepting);
                    session.set_peer_task_gates(peer.task_gates);
                }
            }
            handle
                .inner
                .metrics
                .sessions
                .store(sessions.len() as u64, Ordering::Relaxed);
            let route = best_remote_task(&next.peers, &sessions);
            (retired, route)
        };
        handle.inner.remote_task_route.store(remote_task_route);
        (previous, retired)
    };
    if membership_routing_changed(&previous.peers, &next.peers) {
        let epoch = handle.inner.membership_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(sender) = handle.inner.membership_epoch_tx.lock().as_ref() {
            sender.send_replace(epoch);
        }
    }
    for (node, old) in previous.iter() {
        match next.get(node) {
            None => {
                tracing::info!(peer = %node, "Fabric member left");
                handle.inner.presence.evict_node(*node);
            }
            Some(new) if new.generation != old.generation => {
                tracing::info!(peer = %node, generation = new.generation, "Fabric member restarted");
                handle.inner.presence.evict_node(*node);
            }
            _ => {}
        }
    }
    for node in next.keys().filter(|node| !previous.contains_key(node)) {
        tracing::info!(peer = %node, "Fabric member joined");
    }

    for session in retired {
        retire_session(&handle.inner, session);
    }
}

fn membership_routing_changed(
    previous: &HashMap<NodeId, LivePeer>,
    next: &HashMap<NodeId, LivePeer>,
) -> bool {
    previous.len() != next.len()
        || previous.iter().any(|(node, old)| {
            next.get(node).is_none_or(|new| {
                old.generation != new.generation
                    || old.capabilities != new.capabilities
                    || old.accepting != new.accepting
                    || old.task_gates != new.task_gates
            })
        })
}

fn has_current_session(inner: &Inner, peer: &LivePeer) -> bool {
    inner
        .sessions
        .lock()
        .get(&peer.id)
        .map(|session| {
            !session.is_closed()
                && session.generation == peer.generation
                && session.capabilities == peer.capabilities
        })
        .unwrap_or(false)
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

async fn dial_peer(handle: &FabricHandle, peer: LivePeer) -> std::io::Result<()> {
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
    let remote = tokio::time::timeout(
        Duration::from_secs(2),
        exchange_hello(&mut stream, local_hello(&handle.inner)),
    )
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Fabric hello timeout"))??;
    if remote.node != peer.id
        || remote.generation != peer.generation
        || remote.capabilities != peer.capabilities
        || !peer_is_current_and_allowed(&handle.inner, remote)
    {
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
