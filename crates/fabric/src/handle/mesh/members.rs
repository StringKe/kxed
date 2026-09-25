use super::*;

pub(in crate::handle) fn update_members(handle: &FabricHandle, observed: &LivePeerSnapshot) {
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
    handle
        .inner
        .metrics
        .gossip_auth_reject
        .store(observed.auth_rejects, Ordering::Relaxed);
    if !next.peers.is_empty() {
        handle.inner.observed_peers.store(true, Ordering::Release);
    }
    let observed_nodes = observed.observed_nodes;
    record_quorum_fit(handle, observed_nodes);
    let over_capacity = observed_nodes > MAX_NODES;
    let was_over_capacity = handle
        .inner
        .over_capacity
        .swap(over_capacity, Ordering::AcqRel);
    handle
        .inner
        .metrics
        .over_capacity
        .store(u64::from(over_capacity), Ordering::Relaxed);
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
        advance_membership_epoch(&handle.inner);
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

pub(in crate::handle) fn advance_membership_epoch(inner: &Inner) {
    let epoch = inner.membership_epoch.fetch_add(1, Ordering::AcqRel) + 1;
    if let Some(sender) = inner.membership_epoch_tx.lock().as_ref() {
        sender.send_replace(epoch);
    }
}

/// quorum 只有在超过活节点数的一半时才能保证唯一 owner。配置层只知道本机
/// seeds，比不了实际规模，所以在这里按活节点数给出运行期判据。
fn record_quorum_fit(handle: &FabricHandle, observed_nodes: usize) {
    let peak = handle
        .inner
        .peak_observed_nodes
        .fetch_max(observed_nodes as u64, Ordering::AcqRel)
        .max(observed_nodes as u64) as usize;
    handle
        .inner
        .metrics
        .peak_live_nodes
        .store(peak as u64, Ordering::Relaxed);
    // 告警取高水位：分区后少数派一侧的规模同样缩小，用当前值会让告警恰好在
    // 最危险的一侧熄灭。fail-closed 取当前值：高水位不会自动衰减，一次滚动
    // 扩容的瞬时峰值会把放置面永久关死，只能靠人工复位。
    let undersized = peak > 1 && handle.inner.placement_quorum <= peak / 2;
    let sustained = observed_nodes > 1 && handle.inner.placement_quorum <= observed_nodes / 2;
    let was_undersized = handle
        .inner
        .quorum_undersized
        .swap(undersized, Ordering::AcqRel);
    {
        let mut since = handle.inner.undersized_since.lock();
        match (sustained, since.is_some()) {
            (true, false) => *since = Some(tokio::time::Instant::now()),
            (false, true) => *since = None,
            _ => {}
        }
    }
    handle
        .inner
        .metrics
        .placement_quorum_undersized
        .store(u64::from(undersized), Ordering::Relaxed);
    if undersized && !was_undersized {
        tracing::error!(
            quorum = handle.inner.placement_quorum,
            nodes = observed_nodes,
            peak,
            "fabric.placement.quorum is not a majority of the live nodes; a symmetric partition can elect two owners"
        );
    } else if !undersized && was_undersized {
        tracing::info!(
            quorum = handle.inner.placement_quorum,
            nodes = observed_nodes,
            peak,
            "fabric.placement.quorum is a majority again"
        );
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
                    || old.resident_hosting != new.resident_hosting
                    || old.placement_view != new.placement_view
                    || old.placement_silent != new.placement_silent
            })
        })
}

pub(super) fn has_current_session(inner: &Inner, peer: &LivePeer) -> bool {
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
