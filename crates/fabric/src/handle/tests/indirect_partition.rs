use super::*;

async fn hosting_handle(quorum: u16) -> FabricHandle {
    let mut config = FabricSettings::with_ephemeral_ports().expect("indirect partition config");
    config.capabilities =
        ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::PUBLIC_CONNECTIONS;
    config.placement_quorum = quorum;
    let handle = boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("indirect partition fabric");
    handle.set_resident_hosting(true);
    handle
}

/// 每秒一个 mesh tick，只有 `heard` 经 TCP 推来与本机当前指纹一致的探针。
async fn tick_hearing(handle: &FabricHandle, heard: &[NodeId], duration: Duration) {
    let mut elapsed = Duration::ZERO;
    while elapsed < duration {
        tokio::time::advance(Duration::from_secs(1)).await;
        elapsed += Duration::from_secs(1);
        for node in heard {
            handle.record_test_placement_view(*node, handle.local_projection_digest());
        }
        let members = handle.inner.members.load();
        handle.observe_placement_silence(&members);
        handle.record_silent_peers(&members);
    }
}

/// A-B、B-C 互通而 A-C 不通：gossip 经 B 转发，三方视图相同；A 与 C 互相报告对方静默，
/// 各只有一票，不足 quorum 谁都不排除，A 凭 B 的探针满足 agreement，放置照常成立。
#[tokio::test]
async fn an_indirectly_connected_pair_stays_placed_and_unexcluded() {
    let handle = hosting_handle(2).await;
    let local = handle.local_id();
    let b = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    let c = live_peer(30, 1, ProcessCapabilities::TASK_EXECUTION);
    update_test_members(&handle, &[b.clone(), reporting(&c, &[local])]);
    tokio::time::pause();
    handle.observe_placement_silence(&handle.inner.members.load());
    tick_hearing(
        &handle,
        &[b.id],
        PLACEMENT_PROBE_SILENCE + Duration::from_secs(1),
    )
    .await;

    assert_eq!(handle.placement_silent_reports(), [c.id]);
    let hosts = handle.resident_hosts();
    assert!(hosts.excluded().is_empty(), "{:?}", hosts.excluded());
    assert!(hosts.as_slice().iter().any(|(node, _)| *node == c.id));
    assert!(!hosts.is_degraded(), "{:?}", hosts.degraded_reason());
    assert!(
        handle.placement_agreement().holds(),
        "{:?}",
        handle.placement_agreement()
    );
    let metrics = handle.render_metrics();
    assert!(
        metrics.contains("kxed_fabric_placement_silent_peers 1\n"),
        "{metrics}"
    );
    assert!(
        metrics.contains("kxed_fabric_placement_excluded_peers 0\n"),
        "{metrics}"
    );

    update_test_members(&handle, &[reporting(&b, &[c.id]), reporting(&c, &[local])]);
    handle.observe_placement_silence(&handle.inner.members.load());
    assert_eq!(
        handle.resident_hosts().excluded(),
        [c.id],
        "quorum 个报告者同时报告 C 才排除它"
    );
    tokio::time::resume();
    handle.shutdown().await;
}
