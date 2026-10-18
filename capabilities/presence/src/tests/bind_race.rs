use super::*;
use tokio::sync::mpsc::error::TryRecvError;

struct RaceOutcome {
    canonical: NodeId,
    local_node: NodeId,
    remote_node: NodeId,
    local_closed: bool,
    local_connections: usize,
}

/// 在本机 bind 已登记连接、尚未写入本机 route 的窗口里接纳远端同 uid 的 Put，
/// 远端 Put 的 sequence 由 `remote_wins` 决定落在本机 bind 之前还是之后。
async fn race_remote_put_into_local_bind(remote_wins: bool) -> RaceOutcome {
    let (a_fabric, a_presence, _) = boot_network_presence_without_reconcile(
        FabricSettings::with_isolated_ephemeral_ports().unwrap(),
    )
    .await;
    let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence_without_reconcile(b_config).await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while a_fabric.live_node_generation(b_fabric.local_id())
            != Some(b_fabric.local_generation())
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");
    a_presence.set_single_connection(true);

    let uid = Uid(Bytes::from_static(b"concurrent-single-login"));
    let base = a_presence.next_sequence();
    let seq = if remote_wins { base + (1 << 30) } else { base };
    let remote = Put {
        uid: uid.clone(),
        node: b_fabric.local_id().0,
        generation: b_fabric.local_generation(),
        seq,
    };
    let runtime = a_presence.clone();
    let (applied_sender, applied_receiver) = std::sync::mpsc::channel();
    let applier = std::sync::Arc::new(parking_lot::Mutex::new(None));
    let slot = applier.clone();
    *a_presence.after_local_bind.lock() = Some(Box::new(move || {
        *slot.lock() = Some(std::thread::spawn(move || {
            let applied = runtime.apply_put_value(remote);
            let _ = applied_sender.send(());
            applied
        }));
        let _ = applied_receiver.recv_timeout(Duration::from_millis(500));
    }));

    let id = a_presence.conns.alloc();
    let (sender, mut receiver) = mpsc::channel(4);
    a_presence
        .bind_user(uid.clone(), id, sender)
        .expect("local bind");
    let thread = applier.lock().take().expect("hook ran inside bind");
    thread.join().unwrap().expect("remote Put applied");

    let outcome = RaceOutcome {
        canonical: a_fabric.presence().get(&uid).expect("canonical route").node,
        local_node: a_fabric.local_id(),
        remote_node: b_fabric.local_id(),
        local_closed: receiver.try_recv() == Err(TryRecvError::Disconnected),
        local_connections: a_presence.conns.uid_count(),
    };
    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
    outcome
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_losing_remote_put_during_bind_keeps_the_local_winner_connection() {
    let outcome = race_remote_put_into_local_bind(false).await;
    assert_eq!(outcome.canonical, outcome.local_node);
    assert!(!outcome.local_closed, "LWW winner connection was closed");
    assert_eq!(outcome.local_connections, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_winning_remote_put_during_bind_closes_the_local_connection() {
    let outcome = race_remote_put_into_local_bind(true).await;
    assert_eq!(outcome.canonical, outcome.remote_node);
    assert!(outcome.local_closed, "LWW loser connection stayed open");
    assert_eq!(outcome.local_connections, 0);
}
