use super::*;

fn resync_requests(presence: &PresenceRuntime) -> u64 {
    presence
        .render_metrics()
        .lines()
        .find_map(|line| line.strip_prefix("kxed_presence_resync_request_total "))
        .and_then(|value| value.parse().ok())
        .expect("resync counter is rendered")
}

/// 不完整快照缺的是 owner -> 本机方向，修复靠 owner 在 End 收到 Busy 后重发；
/// 接收端向 owner 反向重发本机快照补不了缺口，只给已过载的一方加负载。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_incomplete_snapshot_does_not_trigger_a_reverse_snapshot() {
    let (a_fabric, a_presence, a_mailbox) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let mut config = FabricConfig::with_ephemeral_ports().unwrap();
    config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;
    let b = b_fabric.local_id();
    tokio::time::sleep(Duration::from_millis(750)).await;
    let a_begins = a_mailbox.align_to_next_sync_from(b).await;
    let resync_before = resync_requests(&b_presence);

    let incomplete = b_presence.apply_sync_frame(SyncFrame::End {
        node: a_fabric.local_id().0,
        generation: a_fabric.local_generation(),
        revision: 1,
        count: 1,
    });
    assert_eq!(incomplete, Err(Reject::Busy));
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    assert_eq!(
        a_mailbox.sync_begins_from(b),
        a_begins,
        "the receiver of an incomplete snapshot sent its own snapshot back to the owner"
    );
    assert!(
        resync_requests(&b_presence) > resync_before,
        "a rejected incomplete snapshot must stay observable"
    );

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}
