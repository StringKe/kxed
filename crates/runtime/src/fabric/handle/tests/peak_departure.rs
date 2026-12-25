use super::*;

async fn handle_with_quorum(quorum: u16) -> FabricHandle {
    let mut config = FabricSettings::with_ephemeral_ports().expect("peak config");
    config.placement_quorum = quorum;
    boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("peak fabric")
}

fn peak(handle: &FabricHandle) -> u64 {
    handle.metrics().peak_live_nodes.load(Ordering::Relaxed)
}

fn peers(ids: &[u128]) -> Vec<LivePeer> {
    ids.iter()
        .map(|id| live_peer(*id, 1, ProcessCapabilities::ALL))
        .collect()
}

/// 优雅离开的对端让高水位降一格；它在 gossip 判死前仍留在视图里，tick 不能把高水位抬回去。
#[tokio::test]
async fn a_graceful_departure_lowers_the_peak() {
    let handle = handle_with_quorum(1).await;
    let members = peers(&[20, 30, 40, 50]);
    update_test_members(&handle, &members);
    assert!(handle.is_placement_quorum_undersized());
    assert!(
        handle
            .render_metrics()
            .contains("kxed_fabric_peak_live_nodes 5\n")
    );

    let departed = session_departure_hook(&handle.inner);
    departed(NodeId(40), 1);
    departed(NodeId(50), 1);
    assert_eq!(peak(&handle), 3);
    update_test_members(&handle, &members);
    assert_eq!(
        peak(&handle),
        3,
        "Departing 之后仍在视图里的成员不计入高水位"
    );
    update_test_members(&handle, &members[..2]);
    assert_eq!(peak(&handle), 3);

    departed(NodeId(40), 1);
    assert_eq!(
        peak(&handle),
        3,
        "同一 (peer, generation) 的 Departing 只扣一次"
    );
    handle.shutdown().await;
}

/// crash 不发 Departing：高水位保持，告警在少数派一侧继续成立。
#[tokio::test]
async fn a_crashed_member_keeps_the_peak() {
    let handle = handle_with_quorum(2).await;
    let members = peers(&[20, 30, 40, 50]);
    update_test_members(&handle, &members);
    assert!(handle.is_placement_quorum_undersized());
    update_test_members(&handle, &members[..1]);
    assert_eq!(peak(&handle), 5);
    assert!(handle.is_placement_quorum_undersized());
    handle.shutdown().await;
}

/// 显式复位返回当前规模，下一个 tick 起告警按新规模判定。
#[tokio::test]
async fn reset_returns_the_current_size() {
    let handle = handle_with_quorum(2).await;
    let members = peers(&[20, 30, 40, 50]);
    update_test_members(&handle, &members);
    update_test_members(&handle, &members[..1]);
    assert!(handle.is_placement_quorum_undersized());

    assert_eq!(handle.reset_peak_live_nodes(), 2);
    assert_eq!(peak(&handle), 2);
    update_test_members(&handle, &members[..1]);
    assert!(!handle.is_placement_quorum_undersized());
    handle.shutdown().await;
}
