use super::*;

fn metric(presence: &PresenceRuntime, series: &str) -> u64 {
    presence
        .render_metrics()
        .lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' ')?.parse().ok())
        .unwrap_or_else(|| panic!("missing series {series}"))
}

fn resync_requests(presence: &PresenceRuntime) -> u64 {
    metric(presence, "kxed_presence_resync_request_total")
}

/// 不完整快照缺的是 owner -> 本机方向，修复靠 owner 下一轮重发；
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
    assert_eq!(incomplete, Err(Reject::NoRoute));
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

/// 同一 revision 的 End 重发必然再被拒，owner 不能把它当拥塞做帧级重试：
/// 一次不完整快照只让接收端计一次 resync，owner 按 incomplete 记一次失败并在下一轮修复。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_incomplete_snapshot_is_reported_once_and_not_retried_as_busy() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let mut config = FabricConfig::with_ephemeral_ports().unwrap();
    config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    config.placement_quorum = 2;
    let (c_fabric, c_presence, c_mailbox) = boot_network_presence(config).await;
    wait_pair_ready(&a_fabric, &c_fabric).await;
    let owner = a_fabric.local_id();
    tokio::time::sleep(Duration::from_millis(750)).await;

    let uid = Uid(Bytes::from_static(b"incomplete-once"));
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    a_presence
        .bind_user(uid.clone(), a_presence.conns.alloc(), sender)
        .expect("bind on the owner");
    tokio::time::timeout(Duration::from_secs(2), async {
        while c_fabric.presence().get_owner(&uid, owner).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the Put never reached the peer");
    let resync_before = resync_requests(&c_presence);
    c_mailbox.drop_next_sync_entry_for(uid);
    // 下一次周期全量在 5 秒内到来，丢掉它的 Entry 让这一轮 End 不完整。
    tokio::time::timeout(Duration::from_secs(10), async {
        while !c_mailbox.sync_entry_dropped() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the periodic snapshot never carried the Entry");
    tokio::time::timeout(Duration::from_secs(2), async {
        while metric(&a_presence, "kxed_presence_sync_failing_peers") != 0
            || metric(
                &a_presence,
                "kxed_presence_sync_failure_total{reason=\"incomplete\"}",
            ) == 0
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the owner never reported and repaired the incomplete snapshot");
    let resync_delta = resync_requests(&c_presence) - resync_before;
    let busy = metric(
        &a_presence,
        "kxed_presence_sync_failure_total{reason=\"busy\"}",
    );
    let incomplete = metric(
        &a_presence,
        "kxed_presence_sync_failure_total{reason=\"incomplete\"}",
    );

    a_presence.shutdown().await.unwrap();
    c_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    c_fabric.shutdown().await;
    assert_eq!(
        resync_delta, 1,
        "the rejected End was resent within the same round"
    );
    assert_eq!(
        busy, 0,
        "an incomplete snapshot was reported as peer congestion"
    );
    assert_eq!(incomplete, 1);
}

/// 时钟超前被拒不会随下一轮重发自愈，owner 不能把它报成可等待的不完整快照。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_snapshot_refused_for_clock_lead_is_not_reported_as_incomplete() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let now_millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    a_presence.observe_sequence((now_millis + 48 * 60 * 60 * 1_000) << 16);
    let mut config = FabricConfig::with_ephemeral_ports().unwrap();
    config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    config.placement_quorum = 2;
    let (c_fabric, c_presence, _) = boot_network_presence(config).await;
    wait_pair_ready(&a_fabric, &c_fabric).await;

    let failures = |reason: &str| {
        metric(
            &a_presence,
            &format!("kxed_presence_sync_failure_total{{reason=\"{reason}\"}}"),
        )
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        while failures("no_route") == 0 && failures("incomplete") == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the owner never reported the refused snapshot");
    let incomplete = failures("incomplete");
    let no_route = failures("no_route");
    let sequence_ahead = metric(&c_presence, "kxed_presence_sequence_ahead_reject_total");

    // C 同样拒收 A 停机时的最终快照，时钟超前不修正就不能干净交接。
    let a_shutdown = a_presence.shutdown().await;
    c_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    c_fabric.shutdown().await;
    assert!(
        matches!(&a_shutdown, Err(crate::PresenceShutdownError::FinalSnapshot(reason)) if reason.contains("NoRoute")),
        "{a_shutdown:?}"
    );
    assert!(
        sequence_ahead > 0,
        "the receiver never refused the clock lead"
    );
    assert_eq!(
        incomplete, 0,
        "a clock-lead refusal was reported as an incomplete snapshot"
    );
    assert!(no_route > 0);
}
