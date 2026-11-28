use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn known_user_route_sends_only_to_the_canonical_owner() {
    let handler_b = CountingHandler::new();
    let handler_c = CountingHandler::new();
    let a = FabricHandle::local_only(CountingHandler::new()).await;
    let b = FabricHandle::local_only(handler_b.clone()).await;
    let c = FabricHandle::local_only(handler_c.clone()).await;
    connect_direct(&a, &b).await.unwrap();
    connect_direct(&a, &c).await.unwrap();

    let uid = Uid(Bytes::from_static(b"single-owner"));
    a.presence().put(uid.clone(), a.local_id(), 1, 1).unwrap();
    a.presence().put(uid.clone(), b.local_id(), 1, 2).unwrap();
    a.presence().put(uid.clone(), c.local_id(), 1, 3).unwrap();
    let local_deliveries = Arc::new(AtomicU64::new(0));
    let local_accepting = Arc::new(AtomicBool::new(false));
    let local_count = local_deliveries.clone();
    let accepting = local_accepting.clone();
    a.set_local_push(move |_, _, _, _| {
        local_count.fetch_add(1, Ordering::Relaxed);
        accepting
            .load(Ordering::Acquire)
            .then_some(())
            .ok_or(Reject::Busy)
    })
    .unwrap();

    assert_eq!(
        a.tell(
            Dest::User(uid.clone()),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::from_static(b"one"),
        ),
        Ok(())
    );
    wait_for_tells(&handler_c, 1).await;
    assert_eq!(handler_b.tells.load(Ordering::Relaxed), 0);
    assert_eq!(local_deliveries.load(Ordering::Relaxed), 0);

    assert_eq!(
        a.tell_acked(
            Dest::User(uid.clone()),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::from_static(b"two"),
            Duration::from_secs(1),
        )
        .await,
        Ok(())
    );
    wait_for_tells(&handler_c, 2).await;
    assert_eq!(handler_b.tells.load(Ordering::Relaxed), 0);

    a.presence().put(uid.clone(), a.local_id(), 1, 4).unwrap();
    local_accepting.store(true, Ordering::Release);
    assert_eq!(
        a.tell(
            Dest::User(uid),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::from_static(b"local"),
        ),
        Ok(())
    );
    assert_eq!(local_deliveries.load(Ordering::Relaxed), 1);
    assert_eq!(handler_c.tells.load(Ordering::Relaxed), 2);

    a.shutdown().await;
    b.shutdown().await;
    c.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ack_table_overload_is_counted_as_busy_tell() {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let remote = FabricHandle::local_only(CountingHandler::new()).await;
    connect_direct(&source, &remote).await.unwrap();
    let uid = Uid(Bytes::from_static(b"ack-overload"));
    source
        .presence()
        .put(uid.clone(), remote.local_id(), remote.local_generation(), 1)
        .unwrap();
    let occupied: Vec<_> = (0..crate::fabric::types::ACK_SLOTS as u128)
        .map(|id| {
            source
                .inner
                .acks
                .insert(
                    NodeId(u128::MAX - id / crate::fabric::types::PEER_ACK_SLOTS as u128),
                    0,
                    id,
                    Duration::from_secs(60),
                )
                .unwrap()
        })
        .collect();

    for dest in [Dest::Node(remote.local_id()), Dest::User(uid)] {
        assert_eq!(
            source
                .tell_acked(
                    dest,
                    crate::fabric::types::KIND_CONNECTION_PUSH,
                    Bytes::new(),
                    Duration::from_secs(1),
                )
                .await,
            Err(AckError::Overloaded)
        );
    }
    let metrics = source.render_metrics();
    assert!(metrics.contains("kxed_fabric_ack_table_full_total 2"));
    assert!(metrics.contains("kxed_fabric_tell_busy_total{target=\"node\"} 1"));
    assert!(metrics.contains("kxed_fabric_tell_busy_total{target=\"user\"} 1"));

    drop(occupied);
    source.shutdown().await;
    remote.shutdown().await;
}

/// 换代时新一代的 Put 可能先于驱逐写入，驱逐只能清掉前代的 route。
#[tokio::test]
async fn a_restarted_member_keeps_routes_written_by_its_new_generation() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    let old = live_peer(10, 1, ProcessCapabilities::ALL);
    update_test_members(&handle, std::slice::from_ref(&old));
    let stale = Uid(Bytes::from_static(b"old-generation"));
    let fresh = Uid(Bytes::from_static(b"new-generation"));
    handle.presence().put(stale.clone(), old.id, 1, 5).unwrap();
    handle.presence().put(fresh.clone(), old.id, 2, 6).unwrap();

    update_test_members(&handle, &[live_peer(10, 2, ProcessCapabilities::ALL)]);
    assert!(handle.presence().get(&stale).is_none());
    assert_eq!(handle.presence().get(&fresh).unwrap().node, old.id);
    assert_eq!(handle.presence().owner_count(old.id), 1);

    update_test_members(&handle, &[]);
    assert!(handle.presence().is_empty());
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn known_dead_owner_does_not_probe_a_live_non_owner() {
    let remote_handler = CountingHandler::new();
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let remote = FabricHandle::local_only(remote_handler.clone()).await;
    connect_direct(&source, &remote).await.unwrap();
    update_test_members(
        &source,
        &[live_peer(
            remote.local_id().0,
            remote.local_generation(),
            ProcessCapabilities::ALL,
        )],
    );
    let local_attempts = Arc::new(AtomicU64::new(0));
    let attempts = local_attempts.clone();
    source
        .set_local_push(move |_, _, _, _| {
            attempts.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
        .unwrap();
    let uid = Uid(Bytes::from_static(b"known-dead"));
    source
        .presence()
        .put(uid.clone(), NodeId(u128::MAX), 1, 1)
        .unwrap();

    assert_eq!(
        source.tell(
            Dest::User(uid.clone()),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::new(),
        ),
        Err(Reject::PeerDead)
    );
    assert_eq!(
        source
            .tell_acked(
                Dest::User(uid),
                crate::fabric::types::KIND_CONNECTION_PUSH,
                Bytes::new(),
                Duration::from_millis(20),
            )
            .await,
        Err(AckError::PeerDead)
    );
    assert_eq!(local_attempts.load(Ordering::Relaxed), 0);
    assert_eq!(remote_handler.tells.load(Ordering::Relaxed), 0);

    source.shutdown().await;
    remote.shutdown().await;
}
