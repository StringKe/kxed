use super::*;

fn with_digest(id: u128, digest: Option<u64>) -> LivePeer {
    LivePeer {
        cluster_consistent: digest,
        ..live_peer(id, 1, ProcessCapabilities::TASK_EXECUTION)
    }
}

fn mismatches(handle: &FabricHandle) -> u64 {
    let metrics = handle.render_metrics();
    let line = metrics
        .lines()
        .find(|line| line.starts_with("kxed_fabric_cluster_consistent_mismatch_total "))
        .unwrap_or_else(|| panic!("counter missing from {metrics}"));
    line.rsplit_once(' ').unwrap().1.parse().unwrap()
}

/// 只有本机与对端都发布了摘要且不同才计数；不一致持续期间每次成员刷新都再计一次，对端改回一致后停止增长。
#[tokio::test]
async fn only_peers_with_a_different_published_digest_are_counted_per_refresh() {
    let handle = FabricHandle::boot(
        FabricSettings::with_ephemeral_ports().expect("config"),
        Arc::new(EchoHandler),
    )
    .await
    .expect("fabric");
    let same = with_digest(20, Some(7));
    let silent = with_digest(30, None);
    let other = with_digest(40, Some(8));

    update_test_members(&handle, &[same.clone(), silent.clone(), other.clone()]);
    assert_eq!(mismatches(&handle), 0, "本机未发布摘要时不比对");

    handle.publish_cluster_consistent(7);
    handle.publish_cluster_consistent(8);
    update_test_members(&handle, &[same.clone(), silent.clone(), other.clone()]);
    assert_eq!(mismatches(&handle), 1, "只取第一次发布的摘要，只有 40 不同");
    update_test_members(&handle, &[same.clone(), silent.clone(), other]);
    assert_eq!(mismatches(&handle), 2);

    update_test_members(&handle, &[same, silent, with_digest(40, Some(7))]);
    assert_eq!(mismatches(&handle), 2);
    handle.shutdown().await;
}
