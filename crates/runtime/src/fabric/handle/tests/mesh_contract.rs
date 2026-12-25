use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smaller_node_dials_and_larger_node_only_accepts_one_session() {
    let (smaller, larger) = boot_controlled_pair("mesh-direction-contract").await;
    // session 建好后 larger 不会再起拨号；等它已起的拨号全部结束，smaller 一侧的 accept 计数才是终值。
    tokio::time::timeout(EVENT_LIMIT, async {
        while !larger.inner.dialing.lock().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("dials started by the larger node did not finish");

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

    old_larger.close(CloseReason::Shutdown);
    tokio::time::timeout(EVENT_LIMIT, async {
        while !old_smaller.is_closed() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("peer did not observe TCP EOF");
    assert_eq!(smaller.live_nodes(), expected);
    assert_eq!(larger.live_nodes(), expected);

    tokio::time::timeout(EVENT_LIMIT, async {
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

/// 定向 gossip 必须真的轮询：按 HashMap 迭代序取下标时每 tick 重排，单个 peer 可能连续多轮不被选中，间隔没有上界。
#[test]
fn directed_gossip_visits_every_peer_in_a_bounded_number_of_rounds() {
    let peers: HashMap<NodeId, LivePeer> = (20..24)
        .map(|id| {
            let peer = live_peer(id, 1, ProcessCapabilities::ALL);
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

/// 指纹不一致也算收到探针：它说明 TCP 面是通的，视图分歧另由 agreement 表达。
#[tokio::test]
async fn members_without_a_recent_probe_are_reported_as_silent() {
    let handle = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    let heard = live_peer(20, 1, ProcessCapabilities::ALL);
    update_test_members(
        &handle,
        &[heard.clone(), live_peer(30, 1, ProcessCapabilities::ALL)],
    );
    handle.record_test_placement_view(heard.id, handle.local_projection_digest() ^ 1);
    handle.record_silent_peers(&handle.inner.members.load());
    assert!(
        handle
            .render_metrics()
            .contains("kxed_fabric_placement_silent_peers 1\n")
    );

    tokio::time::pause();
    tokio::time::advance(PLACEMENT_PROBE_TTL + Duration::from_millis(1)).await;
    handle.record_silent_peers(&handle.inner.members.load());
    assert!(
        handle
            .render_metrics()
            .contains("kxed_fabric_placement_silent_peers 2\n")
    );
    tokio::time::resume();
    handle.shutdown().await;
}

/// TCP 面被中间设备静默回收时不产生任何事件，UDP gossip 仍把对端算作 live，HRW 会一直把约 1/N 的实体判给一个再也送不到的进程。探针停摆超过上限就必须主动拆掉这条 session，让 mesh 在下一个 tick 重新 dial。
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
        sender
            .metrics()
            .silent_session_reaps
            .load(Ordering::Relaxed),
        1
    );

    sender.reap_silent_sessions();
    assert_eq!(
        sender
            .metrics()
            .silent_session_reaps
            .load(Ordering::Relaxed),
        1,
        "记录已随拆连接摘除，不得每 tick 重复判死"
    );
    tokio::time::resume();
    sender.shutdown().await;
    receiver.shutdown().await;
}

/// 装好后一帧探针都没收到的 session 也要按沉默时限回收，否则 mesh 看到 session 在就永不重拨。
#[tokio::test]
async fn a_session_that_never_hears_a_probe_is_reaped_after_the_silence_window() {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = receiver.local_id();
    let session = current_session(&sender, peer).expect("peer session");
    sender.reap_silent_sessions();
    assert!(!session.is_closed(), "刚装好的 session 不得被拆");

    tokio::time::pause();
    tokio::time::advance(PLACEMENT_PROBE_SILENCE - Duration::from_secs(1)).await;
    sender.reap_silent_sessions();
    assert!(!session.is_closed(), "沉默时限从安装时刻起算");
    tokio::time::advance(Duration::from_secs(2)).await;
    sender.reap_silent_sessions();
    assert!(session.is_closed(), "从未收到探针的 session 必须被拆掉");
    assert_eq!(
        sender
            .metrics()
            .silent_session_reaps
            .load(Ordering::Relaxed),
        1
    );
    tokio::time::resume();
    sender.shutdown().await;
    receiver.shutdown().await;
}

/// 握手成功但不在 membership 里的对端被拒绝时必须计数，gossip 未收敛期间的重拨只留 debug 日志；
/// 发起方要收到明确的拒绝，不能先装上一条对端从不读取的 session。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_inbound_peer_outside_membership_is_rejected_and_counted() {
    let handle = FabricHandle::boot(
        FabricSettings::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let stranger = FabricHandle::local_only(CountingHandler::new()).await;
    let stream = TcpStream::connect(handle.cluster_advertise().unwrap())
        .await
        .unwrap();
    let (mut stream, _, _) = exchange_hello(
        stream,
        local_hello(&stranger.inner),
        &WireShapes::default(),
        &stranger.inner.fabric_keys,
        HandshakeRole::Initiator,
    )
    .await
    .expect("loopback handshake");
    let refused = confirm_admission(&mut stream, HandshakeRole::Initiator, true)
        .await
        .expect_err("the responder must refuse a peer outside its membership");
    assert_eq!(refused.kind(), std::io::ErrorKind::ConnectionRefused);
    tokio::time::timeout(EVENT_LIMIT, async {
        while !handle
            .render_metrics()
            .contains("kxed_fabric_accept_peer_reject_total 1")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("an inbound peer outside membership was not counted");
    assert_eq!(handle.session_count(), 0);
    handle.shutdown().await;
    stranger.shutdown().await;
}

/// 上一条 session 留下的过时探针不能缩短新 session 的沉默时限。
#[tokio::test]
async fn a_new_session_gets_a_full_silence_window_despite_a_stale_probe() {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = receiver.local_id();
    let session = current_session(&sender, peer).expect("peer session");
    sender.record_test_placement_view(peer, sender.local_projection_digest());

    tokio::time::pause();
    tokio::time::advance(PLACEMENT_PROBE_SILENCE - Duration::from_secs(1)).await;
    sender.inner.placement_probes.session_installed(peer);
    tokio::time::advance(Duration::from_secs(2)).await;
    sender.reap_silent_sessions();
    assert!(
        !session.is_closed(),
        "新安装的 session 必须拿到完整的沉默时限"
    );
    tokio::time::advance(PLACEMENT_PROBE_SILENCE).await;
    sender.reap_silent_sessions();
    assert!(session.is_closed());
    tokio::time::resume();
    sender.shutdown().await;
    receiver.shutdown().await;
}
