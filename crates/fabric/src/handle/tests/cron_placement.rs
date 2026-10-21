use super::*;

async fn scheduler_handle() -> FabricHandle {
    let mut config = FabricSettings::with_ephemeral_ports().expect("cron placement config");
    config.node_id = NodeId(0);
    config.capabilities =
        ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::TASK_SCHEDULING;
    config.placement_quorum = 2;
    boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("cron placement fabric")
}

fn scheduling_peers(ids: std::ops::RangeInclusive<u128>) -> Vec<LivePeer> {
    ids.map(|id| LivePeer {
        resident_hosting: false,
        ..live_peer(
            id,
            1,
            ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::TASK_SCHEDULING,
        )
    })
    .collect()
}

fn confirm_local_view(handle: &FabricHandle, peers: &[LivePeer]) {
    let view = handle.local_projection_digest();
    for peer in peers {
        handle.record_test_placement_view(peer.id, view);
    }
}

/// facade 的 Cron owner、seen handoff 与定向重宣告都只读这一份候选集与判定。
fn cron_verdict(handle: &FabricHandle) -> (bool, SchedulerPlacement) {
    handle.with_placement_schedulers(|nodes, verdict| (!nodes.is_empty(), verdict))
}

#[tokio::test]
async fn cron_placement_fails_closed_over_the_node_limit() {
    let handle = scheduler_handle().await;
    let peers = scheduling_peers(1..=MAX_NODES as u128);
    update_test_members(&handle, &peers);
    confirm_local_view(&handle, &peers);
    assert!(!handle.is_under_node_limit());

    let (has_candidates, verdict) = cron_verdict(&handle);
    assert!(has_candidates && verdict.agreement().holds());
    assert_eq!(verdict.degraded_reason(), Some(DegradedReason::OverLimit));
    assert!(!verdict.holds(), "越限时 Cron 与 Resident 一样不得发放归属");

    update_test_members(&handle, &peers[..1]);
    confirm_local_view(&handle, &peers[..1]);
    assert!(cron_verdict(&handle).1.holds(), "回到上限以内立刻恢复");
    handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn cron_placement_fails_closed_once_the_quorum_stays_undersized() {
    let handle = scheduler_handle().await;
    let peers = scheduling_peers(1..=4);
    update_test_members(&handle, &peers);
    confirm_local_view(&handle, &peers);
    assert!(
        cron_verdict(&handle).1.holds(),
        "grace 之内不得因为扩容中途的 undersized 关闭 Cron 归属"
    );

    tokio::time::advance(QUORUM_UNDERSIZED_GRACE + Duration::from_secs(1)).await;
    confirm_local_view(&handle, &peers);
    let (has_candidates, verdict) = cron_verdict(&handle);
    assert!(has_candidates && verdict.agreement().holds());
    assert_eq!(
        verdict.degraded_reason(),
        Some(DegradedReason::QuorumUndersized)
    );
    assert!(
        !verdict.holds(),
        "对称分区两侧都能凑满 quorum，不得发放 Cron 归属"
    );
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        verdict.degraded_reason(),
        "Cron 与 Resident 读同一份 fail-closed 判定"
    );
}
