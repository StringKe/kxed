use super::*;

fn hosts_contain(handle: &FabricHandle, node: NodeId) -> bool {
    handle
        .resident_hosts()
        .as_slice()
        .iter()
        .any(|(host, _)| *host == node)
}

fn loads_contain(handle: &FabricHandle, node: NodeId) -> bool {
    handle
        .eligible_task_load_snapshot()
        .iter()
        .any(|(candidate, _)| *candidate == node)
}

async fn wait_until(what: &str, ready: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    while !ready() {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_closed_work_intake_leaves_task_candidates_but_stays_a_resident_host() {
    let sender = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    let receiver = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    connect_direct(&sender, &receiver).await.unwrap();
    sender.set_resident_hosting(true);
    let open = Arc::new(AtomicBool::new(true));
    let gate = open.clone();
    assert!(sender.set_work_intake(move || gate.load(Ordering::Acquire)));
    assert!(!sender.set_work_intake(|| true));
    let mut peer = live_peer(
        receiver.local_id().0,
        receiver.local_generation(),
        ProcessCapabilities::ALL,
    );
    update_test_members(&sender, &[peer.clone()]);
    assert!(loads_contain(&sender, receiver.local_id()));
    assert!(
        sender
            .eligible_task_executors()
            .contains(&receiver.local_id())
    );

    peer.work_intake = false;
    update_test_members(&sender, &[peer]);
    assert!(!sender.is_work_intake_open_on(receiver.local_id()));
    assert!(!loads_contain(&sender, receiver.local_id()));
    assert!(
        !sender
            .eligible_task_executors()
            .contains(&receiver.local_id())
    );
    assert!(hosts_contain(&sender, receiver.local_id()));

    open.store(false, Ordering::Release);
    assert!(!sender.is_work_intake_open());
    assert!(!sender.is_local_task_eligible());
    assert!(sender.is_local_task_capable());
    assert!(!loads_contain(&sender, sender.local_id()));
    assert!(
        !sender
            .eligible_task_executors()
            .contains(&sender.local_id())
    );
    assert!(hosts_contain(&sender, sender.local_id()));
    sender.shutdown().await;
    receiver.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_closed_work_intake_is_gossiped_without_withdrawing_resident_hosting() {
    let (smaller, larger) = boot_controlled_pair("work-intake").await;
    smaller.set_resident_hosting(true);
    larger.set_resident_hosting(true);
    let open = Arc::new(AtomicBool::new(true));
    let gate = open.clone();
    assert!(larger.set_work_intake(move || gate.load(Ordering::Acquire)));
    let peer = larger.local_id();
    wait_until(
        "the peer never became a Task candidate and resident host",
        || loads_contain(&smaller, peer) && hosts_contain(&smaller, peer),
    )
    .await;

    open.store(false, Ordering::Release);
    wait_until(
        "the closed work intake never reached the peer over gossip",
        || !smaller.is_work_intake_open_on(peer),
    )
    .await;
    assert!(!loads_contain(&smaller, peer));
    assert!(!smaller.eligible_task_executors().contains(&peer));
    assert!(hosts_contain(&smaller, peer));
    assert!(hosts_contain(&larger, peer));
    smaller.shutdown().await;
    larger.shutdown().await;
}
