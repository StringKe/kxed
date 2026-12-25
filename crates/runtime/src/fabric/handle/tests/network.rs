use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inbound_desync_drop_is_counted() {
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = b.local_id();
    b.pause_all_peers(true);
    a.inner
        .sessions
        .lock()
        .get(&peer)
        .expect("sender session")
        .grant_test_credit(64);

    let mut accepted = 0;
    tokio::time::timeout(EVENT_LIMIT, async {
        while accepted < 320 {
            match a.tell(Dest::Node(peer), 40, Bytes::from_static(b"over-credit")) {
                Ok(()) => accepted += 1,
                Err(Reject::Busy) => tokio::task::yield_now().await,
                Err(error) => panic!("unexpected send error: {error:?}"),
            }
        }
        while b.inner.metrics.inbound_drop_total() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("reader never observed the over-credit inbound frames");
    assert!(
        b.render_metrics()
            .contains("kxed_fabric_inbound_drop_total{reason=\"drop_oldest\"} ")
    );

    b.pause_all_peers(false);
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_inbound_handshake_is_counted() {
    let handle = FabricHandle::boot(
        FabricSettings::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let stream = TcpStream::connect(handle.cluster_advertise().unwrap())
        .await
        .unwrap();
    drop(stream);
    tokio::time::timeout(EVENT_LIMIT, async {
        while !handle
            .render_metrics()
            .contains("kxed_fabric_accept_handshake_failure_total 1")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("an inbound handshake cut off by the peer was not counted");
    assert!(
        handle
            .render_metrics()
            .contains("kxed_fabric_auth_reject_total 0")
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn shutdown_awaits_tcp_and_membership_sockets() {
    let handle = FabricHandle::boot(
        FabricSettings::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let tcp = handle.cluster_advertise().unwrap();
    let udp = handle.gossip_advertise().unwrap();
    handle.shutdown().await;
    assert!(!handle.is_running());

    let rebound_tcp = TcpListener::bind(tcp).await.unwrap();
    let rebound_udp = std::net::UdpSocket::bind(udp).unwrap();
    drop(rebound_tcp);
    drop(rebound_udp);
}

#[tokio::test]
async fn member_generation_capabilities_and_presence_follow_membership_truth() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    let executor = live_peer(
        10,
        7,
        ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::TASK_SCHEDULING,
    );
    let public = live_peer(11, 3, ProcessCapabilities::PUBLIC_CONNECTIONS);
    update_test_members(&handle, &[executor.clone(), public.clone()]);

    assert!(peer_is_current_and_allowed(
        &handle.inner,
        PeerHello {
            node: executor.id,
            generation: 7,
            capabilities: executor.capabilities,
            task_gates: executor.task_gates,
        }
    ));
    assert!(!peer_is_current_and_allowed(
        &handle.inner,
        PeerHello {
            node: executor.id,
            generation: 6,
            capabilities: executor.capabilities,
            task_gates: executor.task_gates,
        }
    ));
    assert!(!peer_is_current_and_allowed(
        &handle.inner,
        PeerHello {
            node: executor.id,
            generation: 7,
            capabilities: ProcessCapabilities::TASK_EXECUTION,
            task_gates: executor.task_gates,
        }
    ));
    assert!(handle.eligible_task_executors().contains(&executor.id));
    assert!(!handle.eligible_task_executors().contains(&public.id));

    let uid = Uid(Bytes::from_static(b"member-owned"));
    handle
        .presence()
        .put(uid.clone(), executor.id, executor.generation, 1)
        .unwrap();
    handle
        .presence()
        .put(uid.clone(), handle.local_id(), handle.local_generation(), 2)
        .unwrap();
    update_test_members(&handle, &[public]);
    assert_eq!(
        handle.presence().owners(&uid),
        vec![crate::fabric::session::PresenceEntry {
            node: handle.local_id(),
            seq: 2,
        }]
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn exact_task_frames_are_rejected_before_an_ineligible_session() {
    let sender = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    let public_handler = CountingHandler::new();
    let public = local_with_capabilities(
        ProcessCapabilities::PUBLIC_CONNECTIONS,
        public_handler.clone(),
    )
    .await;
    connect_direct(&sender, &public)
        .await
        .expect("capability session");
    let public_id = public.local_id();
    let credit = sender.outbound_credit(public_id);

    assert_eq!(
        sender.tell(
            Dest::Node(public_id),
            KIND_TASK_EXECUTE,
            Bytes::from_static(b"secret"),
        ),
        Err(Reject::Busy)
    );
    assert_eq!(
        sender
            .tell_acked(
                Dest::Node(public_id),
                KIND_TASK_EXECUTE,
                Bytes::from_static(b"secret"),
                Duration::from_secs(1),
            )
            .await,
        Err(AckError::Busy)
    );
    assert_eq!(
        sender
            .ask(
                Dest::Node(public_id),
                KIND_TASK_EXECUTE,
                Bytes::from_static(b"secret"),
                Duration::from_secs(1),
            )
            .await,
        Err(AskError::Busy)
    );
    assert_eq!(public_handler.tells.load(Ordering::Relaxed), 0);
    assert_eq!(sender.outbound_credit(public_id), credit);
    let metrics = sender.render_metrics();
    assert!(metrics.contains("kxed_fabric_tell_busy_total{target=\"node\"} 2"));
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"busy\"} 2"));
    assert!(metrics.contains("kxed_fabric_ask_in_flight 0"));
    assert!(metrics.contains("kxed_fabric_ack_in_flight 0"));

    sender.shutdown().await;
    public.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scheduling_and_public_delivery_follow_independent_capability_bits() {
    let sender = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    let background_handler = CountingHandler::new();
    let background = local_with_capabilities(
        ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::TASK_SCHEDULING,
        background_handler.clone(),
    )
    .await;
    let public_handler = CountingHandler::new();
    let public = local_with_capabilities(
        ProcessCapabilities::PUBLIC_CONNECTIONS,
        public_handler.clone(),
    )
    .await;
    connect_direct(&sender, &background).await.unwrap();
    connect_direct(&sender, &public).await.unwrap();

    let background_credit = sender.outbound_credit(background.local_id());
    assert_eq!(
        sender.tell(
            Dest::Node(background.local_id()),
            KIND_CONNECTION_PUSH,
            Bytes::new(),
        ),
        Err(Reject::Busy)
    );
    assert_eq!(
        sender.outbound_credit(background.local_id()),
        background_credit
    );
    let public_credit = sender.outbound_credit(public.local_id());
    assert_eq!(
        sender.tell(Dest::Node(public.local_id()), KIND_CRON_SEEN, Bytes::new(),),
        Err(Reject::Busy)
    );
    assert_eq!(sender.outbound_credit(public.local_id()), public_credit);

    sender
        .tell(
            Dest::Node(background.local_id()),
            KIND_CRON_SEEN,
            Bytes::new(),
        )
        .unwrap();
    update_test_members(
        &sender,
        &[
            live_peer(
                background.local_id().0,
                background.local_generation(),
                background.capabilities(),
            ),
            live_peer(
                public.local_id().0,
                public.local_generation(),
                public.capabilities(),
            ),
        ],
    );
    sender
        .tell(
            Dest::Topic(TopicId(Bytes::from_static(b"public-only"))),
            KIND_BROADCAST,
            Bytes::new(),
        )
        .unwrap();
    wait_for_tells(&background_handler, 1).await;
    wait_for_tells(&public_handler, 1).await;
    assert_eq!(background_handler.tells.load(Ordering::Relaxed), 1);

    sender.shutdown().await;
    background.shutdown().await;
    public.shutdown().await;
}

/// 越过 32 只让放置面 fail-closed，连接面继续接客：把 HTTP/WebSocket/TCP/UDP 一起 503 会让第 33 个进程上线即打掉整个大区，而它们不依赖候选集一致性。
#[tokio::test]
async fn over_capacity_degrades_placement_without_closing_admission() {
    let mut config = FabricSettings::with_ephemeral_ports().expect("config");
    config.node_id = NodeId(0);
    let handle = boot_inner(config, CountingHandler::new(), false, Arc::new(|| true))
        .await
        .expect("fabric");
    let peers: Vec<_> = (1..=MAX_NODES)
        .map(|id| live_peer(id as u128, 1, ProcessCapabilities::ALL))
        .collect();
    let at_limit = &peers[..MAX_NODES - 1];
    update_test_members(&handle, at_limit);
    assert_eq!(handle.chitchat_live(), MAX_NODES as u64);
    assert!(
        handle.is_under_node_limit(),
        "恰好 MAX_NODES 个成员仍在上限内"
    );
    assert_eq!(handle.metrics().over_capacity.load(Ordering::Relaxed), 0);
    assert_ne!(
        handle.resident_hosts().degraded_reason(),
        Some(DegradedReason::OverLimit)
    );

    update_test_members(&handle, &peers);
    assert_eq!(handle.chitchat_live(), (MAX_NODES + 1) as u64);
    assert_eq!(handle.live_nodes().len(), MAX_NODES);
    assert!(!handle.is_under_node_limit());
    assert_eq!(
        handle.metrics().over_capacity.load(Ordering::Relaxed),
        1,
        "越过上限必须有显式信号"
    );
    assert!(handle.is_accepting(), "连接面不因放置面 fail-closed 而关闭");
    assert!(handle.is_ready());
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        Some(DegradedReason::OverLimit),
        "放置面仍然 fail-closed"
    );

    update_test_members(&handle, at_limit);
    assert!(handle.is_under_node_limit());
    assert_eq!(handle.metrics().over_capacity.load(Ordering::Relaxed), 0);
    assert_ne!(
        handle.resident_hosts().degraded_reason(),
        Some(DegradedReason::OverLimit)
    );
    handle.shutdown().await;
}
