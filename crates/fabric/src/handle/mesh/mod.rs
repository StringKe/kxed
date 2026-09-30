use super::*;

pub(super) mod accept;
mod members;
pub(super) mod seed;
mod socket;

pub(super) use members::update_members;
use members::{advance_membership_epoch, has_current_session};
use socket::enable_liveness_bounds;

/// mesh tick 固定 100ms：它还要驱动成员刷新、放置探针与 session 收割，
/// 这三件事的节奏不随 gossip 间隔变化。定向 gossip 只按整数个 tick 抽稀。
pub(super) const MESH_TICK: Duration = Duration::from_millis(100);

/// 稳态下每隔多少个 tick 做一次定向 gossip；由 `fabric.detector.gossip_interval_ms`
/// 换算，否则配置改了间隔而 mesh 仍按固定 500ms 推送。
pub(super) fn gossip_ticks(interval: Duration) -> u64 {
    let ticks = interval.as_millis() / MESH_TICK.as_millis();
    (ticks as u64).max(1)
}

pub(super) async fn mesh_loop(handle: FabricHandle, membership: Arc<Membership>) {
    let mut interval = tokio::time::interval(MESH_TICK);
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
        handle.retain_departed_peers(&peers);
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
        let ticks = if bootstrap {
            1
        } else {
            handle.inner.gossip_ticks
        };
        if membership_tick.is_multiple_of(ticks) {
            let peer = next_gossip_peer(&peers, gossip_cursor);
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
            .set_kv("work_intake", &handle.work_intake_open().to_string())
            .await;
        if handle.observe_placement_silence(&peers) {
            advance_membership_epoch(&handle.inner);
        }
        membership
            .set_kv(
                "placement_silent",
                &crate::membership::placement_silent_gossip_value(
                    &handle.placement_silent_reports(),
                ),
            )
            .await;
        membership
            .set_kv(
                "placement_view",
                &crate::membership::placement_view_gossip_value(handle.local_projection_digest()),
            )
            .await;

        handle.publish_placement_view(&peers);
        handle.record_silent_peers(&peers);
        handle.reap_silent_sessions();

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
                    dial_handle
                        .inner
                        .metrics
                        .dial_failed
                        .fetch_add(1, Ordering::Relaxed);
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

/// MembershipProjection 每 tick 用新的 RandomState 重建，HashMap 迭代序不稳定；
/// 按 NodeId 全序取下标才是文档承诺的轮询，单个 peer 的定向 gossip 间隔才有上界。
pub(super) fn next_gossip_peer(peers: &MembershipProjection, cursor: usize) -> Option<&LivePeer> {
    let mut ordered: Vec<NodeId> = peers.keys().copied().collect();
    ordered.sort_unstable();
    let node = ordered.get(cursor % ordered.len().max(1))?;
    peers.get(node)
}

/// 接纳确认与 `install_session` 用同一组拒绝条件：确认之后安装才拒绝，
/// 对端已装上的 session 只会读到 EOF，其上的 ask 被结算成 Interrupted。
pub(super) fn session_admissible(inner: &Inner, hello: PeerHello) -> bool {
    peer_is_current_and_allowed(inner, hello)
        && !session_refused(inner, &inner.sessions.lock(), hello.node, hello.generation)
}

fn session_refused(
    inner: &Inner,
    sessions: &HashMap<NodeId, Arc<Session>>,
    peer: NodeId,
    generation: u64,
) -> bool {
    let stale_or_duplicate = sessions
        .get(&peer)
        .is_some_and(|current| !current.is_closed() && current.generation >= generation);
    let over_capacity = sessions.len() >= MAX_NODES - 1 && !sessions.contains_key(&peer);
    inner.closed.load(Ordering::Acquire) || stale_or_duplicate || over_capacity
}

pub(super) fn install_session(inner: &Arc<Inner>, session: Arc<Session>) -> bool {
    let route_token = inner.next_session_route.fetch_add(1, Ordering::Relaxed);
    session.set_route_token(route_token);
    session.set_departure_hook(session_departure_hook(inner));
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
        if session_refused(inner, &sessions, session.peer, session.generation) {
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
        // 重新连上就说明对端还在，上一次的离开记录不再适用。
        inner.departed_peers.lock().remove(&session.peer);
        inner.placement_probes.session_installed(session.peer);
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
    enable_liveness_bounds(&stream);
    let hello = tokio::time::timeout(Duration::from_secs(2), async {
        let remote = exchange_hello(
            &mut stream,
            local_hello(&handle.inner),
            handle.inner.auth_key.as_ref(),
            HandshakeRole::Initiator,
        )
        .await?;
        let admitted = remote.node == peer.id
            && remote.generation == peer.generation
            && remote.capabilities == peer.capabilities
            && session_admissible(&handle.inner, remote);
        confirm_admission(&mut stream, HandshakeRole::Initiator, admitted).await?;
        Ok::<_, std::io::Error>((remote, admitted))
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Fabric hello timeout"))?;
    let remote = match hello {
        Ok((remote, true)) => remote,
        Ok((_, false)) => {
            tracing::warn!(peer = %peer.id, addr = %peer.fabric_addr, "dialed Fabric peer was not admitted locally");
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "Fabric peer not admitted locally",
            ));
        }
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
            } else if hello_version_mismatch(&error).is_some() {
                accept::version_mismatch(&handle.inner, peer.fabric_addr, &error);
            }
            return Err(error);
        }
    };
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
