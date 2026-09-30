use super::*;

use std::sync::atomic::AtomicUsize;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_count_is_published_in_membership() {
    let first = FabricHandle::boot(
        FabricConfig::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    first.set_connection_count(7);
    let mut second_config = FabricConfig::with_ephemeral_ports().unwrap();
    second_config.seeds = vec![first.gossip_advertise().unwrap().to_string()];
    second_config.placement_quorum = 2;
    let second = FabricHandle::boot(second_config, CountingHandler::new())
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if second
                .inner
                .members
                .load()
                .get(&first.local_id())
                .is_some_and(|peer| peer.conn_count == 7)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("initial conn_count did not reach the peer membership view");

    first.set_connection_count(9);
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if second
                .inner
                .members
                .load()
                .get(&first.local_id())
                .is_some_and(|peer| peer.conn_count == 9)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("updated conn_count did not reach the peer membership view");

    first.shutdown().await;
    second.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unresolved_hostname_seed_is_retried_until_membership_and_session_form() {
    let first = FabricHandle::boot(
        FabricConfig::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let seed_address = first.gossip_advertise().unwrap();
    let available = Arc::new(AtomicBool::new(false));
    let attempts = Arc::new(AtomicUsize::new(0));

    let mut second_config = FabricConfig::with_ephemeral_ports().unwrap();
    second_config.seeds = vec!["late-seed.invalid:7901".to_string()];
    second_config.placement_quorum = 2;
    let lookup_available = available.clone();
    let lookup_attempts = attempts.clone();
    let second = tokio::time::timeout(
        Duration::from_secs(1),
        boot_inner_with_seed_lookup(
            second_config,
            CountingHandler::new(),
            true,
            Arc::new(|| true),
            Duration::from_millis(10),
            move |seed| {
                let lookup_available = lookup_available.clone();
                let lookup_attempts = lookup_attempts.clone();
                async move {
                    assert_eq!(seed, "late-seed.invalid:7901");
                    lookup_attempts.fetch_add(1, Ordering::SeqCst);
                    Ok(lookup_available
                        .load(Ordering::SeqCst)
                        .then_some(seed_address)
                        .into_iter()
                        .collect())
                }
            },
        ),
    )
    .await
    .expect("unresolved hostname must not block boot")
    .unwrap();

    tokio::time::timeout(Duration::from_secs(1), async {
        while attempts.load(Ordering::SeqCst) < 3 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("hostname seed was not retried");
    assert!(second.is_ready());
    assert_eq!(second.chitchat_live(), 1);
    assert_eq!(second.session_count(), 0);

    available.store(true, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if first.chitchat_live() == 2
                && second.chitchat_live() == 2
                && first.session_count() == 1
                && second.session_count() == 1
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("resolved hostname did not form membership and session");

    first.shutdown().await;
    second.shutdown().await;
}

#[tokio::test]
async fn membership_watch_only_tracks_routing_identity_changes_and_closes() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    let mut changes = handle.subscribe_membership();
    assert_eq!(*changes.borrow(), 0);

    update_test_members(&handle, &[]);
    assert!(
        tokio::time::timeout(Duration::from_millis(20), changes.changed())
            .await
            .is_err()
    );

    let executor = live_peer(
        10,
        1,
        NodeCapabilities::TASK_EXECUTION | NodeCapabilities::TASK_SCHEDULING,
    );
    update_test_members(&handle, std::slice::from_ref(&executor));
    changes.changed().await.unwrap();
    assert_eq!(*changes.borrow_and_update(), 1);

    let mut observational_update = executor.clone();
    observational_update.queue_depth += 1;
    observational_update.conn_count += 1;
    observational_update.fabric_addr = "127.0.0.1:3".parse().unwrap();
    update_test_members(&handle, &[observational_update]);
    assert!(
        tokio::time::timeout(Duration::from_millis(20), changes.changed())
            .await
            .is_err()
    );

    let restarted = live_peer(
        10,
        2,
        NodeCapabilities::TASK_EXECUTION | NodeCapabilities::TASK_SCHEDULING,
    );
    update_test_members(&handle, &[restarted]);
    changes.changed().await.unwrap();
    assert_eq!(*changes.borrow_and_update(), 2);

    handle.shutdown().await;
    assert!(changes.changed().await.is_err());
}

#[tokio::test]
async fn eligibility_projection_tracks_capabilities_acceptance_and_local_gate() {
    let local_accepting = Arc::new(AtomicBool::new(true));
    let mut config = FabricConfig::with_ephemeral_ports().expect("config");
    config.node_id = NodeId(20);
    config.capabilities = NodeCapabilities::ALL;
    let gate = local_accepting.clone();
    let handle = boot_inner(
        config,
        CountingHandler::new(),
        false,
        Arc::new(move || gate.load(Ordering::Acquire)),
    )
    .await
    .expect("fabric");
    let mut unavailable = live_peer(
        15,
        1,
        NodeCapabilities::TASK_EXECUTION | NodeCapabilities::TASK_SCHEDULING,
    );
    unavailable.accepting = false;
    update_test_members(
        &handle,
        &[
            live_peer(
                30,
                1,
                NodeCapabilities::TASK_EXECUTION | NodeCapabilities::TASK_SCHEDULING,
            ),
            live_peer(5, 1, NodeCapabilities::PUBLIC_CONNECTIONS),
            live_peer(10, 1, NodeCapabilities::ALL),
            unavailable,
            live_peer(
                30,
                2,
                NodeCapabilities::TASK_EXECUTION | NodeCapabilities::TASK_SCHEDULING,
            ),
        ],
    );

    let projected = handle.with_eligible_task_schedulers(<[NodeId]>::to_vec);
    assert_eq!(projected, vec![NodeId(10), NodeId(20), NodeId(30)]);
    assert_eq!(handle.eligible_task_schedulers(), projected);
    assert_eq!(
        handle.eligible_task_executors(),
        vec![NodeId(10), NodeId(20), NodeId(30)]
    );
    assert_eq!(handle.live_node_generation(NodeId(30)), Some(2));

    local_accepting.store(false, Ordering::Release);
    assert_eq!(
        handle.with_eligible_task_schedulers(<[NodeId]>::to_vec),
        vec![NodeId(10), NodeId(30)]
    );

    let mut stopped = live_peer(
        30,
        3,
        NodeCapabilities::TASK_EXECUTION | NodeCapabilities::TASK_SCHEDULING,
    );
    stopped.accepting = false;
    update_test_members(
        &handle,
        &[
            live_peer(10, 2, NodeCapabilities::TASK_EXECUTION),
            live_peer(25, 9, NodeCapabilities::TASK_SCHEDULING),
            stopped,
        ],
    );
    assert_eq!(
        handle.with_eligible_task_schedulers(<[NodeId]>::to_vec),
        vec![NodeId(25)]
    );
    assert_eq!(handle.eligible_task_executors(), vec![NodeId(10)]);
    handle.shutdown().await;
}

#[tokio::test]
async fn task_load_routes_require_a_current_connected_session() {
    let sender = local_with_capabilities(NodeCapabilities::ALL, CountingHandler::new()).await;
    let receiver = local_with_capabilities(NodeCapabilities::ALL, CountingHandler::new()).await;
    connect_direct(&sender, &receiver).await.unwrap();
    sender.set_queue_depth(7);
    let mut peer = live_peer(
        receiver.local_id().0,
        receiver.local_generation(),
        NodeCapabilities::ALL,
    );
    peer.queue_depth = 11;
    update_test_members(&sender, &[peer.clone()]);
    let mut expected = vec![(sender.local_id(), 7), (receiver.local_id(), 11)];
    expected.sort_by_key(|(node, _)| *node);
    assert_eq!(
        sender.eligible_task_load_snapshot().as_slice(),
        expected.as_slice()
    );
    assert_eq!(sender.eligible_task_loads(), expected);

    sender
        .inner
        .sessions
        .lock()
        .get(&receiver.local_id())
        .unwrap()
        .close(CloseReason::Shutdown);
    assert_eq!(
        sender.eligible_task_load_snapshot().as_slice(),
        &[(sender.local_id(), 7)]
    );
    assert_eq!(sender.eligible_task_loads(), vec![(sender.local_id(), 7)]);
    connect_direct(&sender, &receiver).await.unwrap();
    update_test_members(&sender, &[peer.clone()]);
    assert_eq!(sender.eligible_task_loads(), expected);
    peer.generation += 1;
    update_test_members(&sender, &[peer]);
    assert_eq!(sender.eligible_task_loads(), vec![(sender.local_id(), 7)]);
    sender.shutdown().await;
    receiver.shutdown().await;
}
