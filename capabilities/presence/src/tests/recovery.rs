use super::*;

/// 收到不完整快照只说明与该 owner 之间的同步出了问题，接收端只向它提前发本机快照；
/// 其余健康对端继续按增量与 5 秒周期全量，不陪着重收整份快照。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_incomplete_snapshot_only_resyncs_the_sending_owner() {
    let (a_fabric, a_presence, a_mailbox) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let seeded = || {
        let mut config = FabricConfig::with_ephemeral_ports().unwrap();
        config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
        config.placement_quorum = 2;
        config
    };
    let (b_fabric, b_presence, _) = boot_network_presence(seeded()).await;
    let (c_fabric, c_presence, c_mailbox) = boot_network_presence(seeded()).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while [&a_fabric, &b_fabric, &c_fabric]
            .iter()
            .any(|fabric| fabric.session_count() != 2)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric trio did not converge");
    let b = b_fabric.local_id();
    tokio::time::sleep(Duration::from_millis(750)).await;
    let c_begins = c_mailbox.align_to_next_sync_from(b).await;
    let a_begins = a_mailbox.sync_begins_from(b);

    let incomplete = b_presence.apply_sync_frame(SyncFrame::End {
        node: a_fabric.local_id().0,
        generation: a_fabric.local_generation(),
        revision: 1,
        count: 1,
    });
    assert_eq!(incomplete, Err(Reject::Busy));
    tokio::time::timeout(Duration::from_secs(2), async {
        while a_mailbox.sync_begins_from(b) == a_begins {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the owner that sent the incomplete snapshot was not resynced");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        c_mailbox.sync_begins_from(b),
        c_begins,
        "a healthy peer was sent a recovery snapshot"
    );

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    c_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
    c_fabric.shutdown().await;
}
