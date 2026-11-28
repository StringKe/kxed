use super::support::wait_initial_snapshots;
use super::*;

/// 慢对端使单轮快照拉长时，本机登记的陈旧路由清扫仍在一个周期内独立完成。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_snapshot_round_does_not_hold_back_the_stale_route_sweep() {
    const OWNED: usize = 4096;
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut c_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    c_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    c_config.placement_quorum = 2;
    let (c_fabric, c_presence, c_mailbox) = boot_network_presence(c_config).await;
    let owner = a_fabric.local_id();
    tokio::time::timeout(EVENT_LIMIT, async {
        while c_fabric.session_count() != 1 || c_mailbox.sync_begins() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");
    wait_initial_snapshots(&[&a_presence, &c_presence]).await;
    let initial_begins = c_mailbox.sync_begins();

    // 每次暂停都短于单帧 500ms 的 Busy 重试上限，A 不会把 C 踢出本轮，单轮因此持续数秒。
    let pacing = Arc::new(AtomicBool::new(true));
    let pacer = tokio::spawn({
        let (c_fabric, pacing) = (c_fabric.clone(), pacing.clone());
        async move {
            while pacing.load(Ordering::Acquire) {
                c_fabric.pause_peer(owner, true);
                tokio::time::sleep(Duration::from_millis(400)).await;
                c_fabric.pause_peer(owner, false);
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
    });
    // 限速中的 C 耗尽信用后 Put 返回 Busy 触发恢复，A 的下一轮快照携带全部路由。
    let mut receivers = Vec::new();
    for index in 0..OWNED {
        let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
        a_presence
            .bind_user(
                Uid(Bytes::from(format!("owned-{index}"))),
                a_presence.conns.alloc(),
                sender,
            )
            .expect("bind while the peer is slow");
        receivers.push(receiver);
    }
    tokio::time::timeout(EVENT_LIMIT, async {
        while c_mailbox.sync_begins() == initial_begins {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the recovery snapshot never reached the slow peer");

    let stale = Uid(Bytes::from_static(b"stale-remote-route"));
    let peer = c_fabric.local_id();
    a_fabric
        .presence()
        .put(stale.clone(), peer, c_fabric.local_generation(), 1)
        .unwrap();
    a_fabric
        .presence()
        .defer_owner_sync(peer, a_presence.next_sequence());
    tokio::time::timeout(EVENT_LIMIT, async {
        while a_fabric.presence().get(&stale).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sweep waited for the whole snapshot round");
    assert!(
        c_fabric.presence().owner_entries(owner).len() < OWNED,
        "the snapshot round finished before the sweep was checked"
    );

    pacing.store(false, Ordering::Release);
    pacer.await.unwrap();
    c_fabric.pause_peer(owner, false);
    a_presence.shutdown().await.unwrap();
    c_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    c_fabric.shutdown().await;
}
