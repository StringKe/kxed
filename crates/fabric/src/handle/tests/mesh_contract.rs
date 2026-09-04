fn controlled_config(node: u128, cluster: &str) -> FabricConfig {
    let mut config = FabricConfig::with_ephemeral_ports().unwrap();
    config.node_id = NodeId(node);
    config.generation = 1;
    config.cluster_id = cluster.to_string();
    config
}

async fn boot_controlled_pair(cluster: &str) -> (FabricHandle, FabricHandle) {
    let larger = FabricHandle::boot(controlled_config(200, cluster), CountingHandler::new())
        .await
        .unwrap();
    let mut smaller_config = controlled_config(100, cluster);
    smaller_config.seeds = vec![larger.gossip_advertise().unwrap().to_string()];
    smaller_config.placement_quorum = 2;
    let smaller = FabricHandle::boot(smaller_config, CountingHandler::new())
        .await
        .unwrap();
    wait_for_pair(&smaller, &larger).await;
    (smaller, larger)
}

async fn wait_for_pair(smaller: &FabricHandle, larger: &FabricHandle) {
    let expected = vec![smaller.local_id(), larger.local_id()];
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if smaller.live_nodes() == expected
                && larger.live_nodes() == expected
                && smaller.session_count() == 1
                && larger.session_count() == 1
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("controlled Fabric pair did not converge");
}

fn current_session(handle: &FabricHandle, peer: NodeId) -> Option<Arc<Session>> {
    handle.inner.sessions.lock().get(&peer).cloned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smaller_node_dials_and_larger_node_only_accepts_one_session() {
    let (smaller, larger) = boot_controlled_pair("mesh-direction-contract").await;
    tokio::time::sleep(Duration::from_millis(250)).await;

    assert!(smaller.local_id() < larger.local_id());
    assert!(smaller.inner.dial_attempts.load(Ordering::Relaxed) > 0);
    assert_eq!(larger.inner.dial_attempts.load(Ordering::Relaxed), 0);
    assert_eq!(
        smaller.inner.accepted_connections.load(Ordering::Relaxed),
        0
    );
    assert!(larger.inner.accepted_connections.load(Ordering::Relaxed) > 0);
    assert_eq!(smaller.session_count(), 1);
    assert_eq!(larger.session_count(), 1);
    assert_eq!(smaller.inner.sessions.lock().len(), 1);
    assert_eq!(larger.inner.sessions.lock().len(), 1);

    smaller.shutdown().await;
    larger.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tcp_eof_replaces_only_the_session_while_membership_stays_live() {
    let (smaller, larger) = boot_controlled_pair("mesh-eof-contract").await;
    let expected = vec![smaller.local_id(), larger.local_id()];
    let old_smaller = current_session(&smaller, larger.local_id()).unwrap();
    let old_larger = current_session(&larger, smaller.local_id()).unwrap();
    let initial_dials = smaller.inner.dial_attempts.load(Ordering::Relaxed);

    old_larger.close();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !old_smaller.is_closed() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("peer did not observe TCP EOF");
    assert_eq!(smaller.live_nodes(), expected);
    assert_eq!(larger.live_nodes(), expected);

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            assert_eq!(smaller.live_nodes(), expected);
            assert_eq!(larger.live_nodes(), expected);
            if let (Some(smaller_new), Some(larger_new)) = (
                current_session(&smaller, larger.local_id()),
                current_session(&larger, smaller.local_id()),
            ) {
                if !smaller_new.is_closed()
                    && !larger_new.is_closed()
                    && !Arc::ptr_eq(&smaller_new, &old_smaller)
                    && !Arc::ptr_eq(&larger_new, &old_larger)
                {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("live peer session was not reconnected");

    assert!(smaller.inner.dial_attempts.load(Ordering::Relaxed) > initial_dials);
    assert_eq!(larger.inner.dial_attempts.load(Ordering::Relaxed), 0);
    assert_eq!(smaller.session_count(), 1);
    assert_eq!(larger.session_count(), 1);

    smaller.shutdown().await;
    larger.shutdown().await;
}

/// 定向 gossip 必须真的轮询：按 HashMap 迭代序取下标时每 tick 重排，
/// 单个 peer 可能连续多轮不被选中，间隔没有上界。
#[test]
fn directed_gossip_visits_every_peer_in_a_bounded_number_of_rounds() {
    let peers: HashMap<NodeId, LivePeer> = (20..24)
        .map(|id| {
            let peer = live_peer(id, 1, NodeCapabilities::ALL);
            (peer.id, peer)
        })
        .collect();
    let projection = MembershipProjection::from_peers(peers.clone());
    let visited: HashSet<NodeId> = (0..peers.len())
        .filter_map(|cursor| next_gossip_peer(&projection, cursor).map(|peer| peer.id))
        .collect();
    assert_eq!(visited.len(), peers.len(), "一轮内每个 peer 都必须被访问到");
    assert!(next_gossip_peer(&MembershipProjection::empty(), 0).is_none());
}

/// TCP 面被中间设备静默回收时不产生任何事件，UDP gossip 仍把对端算作 live，
/// HRW 会一直把约 1/N 的实体判给一个再也送不到的进程。探针停摆超过上限就必须
/// 主动拆掉这条 session，让 mesh 在下一个 tick 重新 dial。
#[tokio::test]
async fn a_silent_session_is_reaped_so_mesh_can_redial() {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = receiver.local_id();
    let session = current_session(&sender, peer).expect("peer session");
    sender.record_test_placement_view(peer, sender.local_projection_digest());
    sender.reap_silent_sessions();
    assert!(!session.is_closed(), "刚证实过的 session 不得被拆");

    tokio::time::pause();
    tokio::time::advance(PLACEMENT_PROBE_SILENCE + Duration::from_secs(1)).await;
    sender.reap_silent_sessions();
    assert!(session.is_closed(), "长时间沉默的 session 必须被拆掉");
    assert_eq!(
        sender.metrics().silent_session_reaped.load(Ordering::Relaxed),
        1
    );

    sender.reap_silent_sessions();
    assert_eq!(
        sender.metrics().silent_session_reaped.load(Ordering::Relaxed),
        1,
        "记录已随拆连接摘除，不得每 tick 重复判死"
    );
    tokio::time::resume();
    sender.shutdown().await;
    receiver.shutdown().await;
}
