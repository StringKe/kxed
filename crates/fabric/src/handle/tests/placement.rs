use crate::placement;

async fn placement_capable_handle() -> FabricHandle {
    local_with_capabilities(
        NodeCapabilities::TASK_EXECUTION | NodeCapabilities::PUBLIC_CONNECTIONS,
        Arc::new(EchoHandler),
    )
    .await
}

fn eligible_peer(id: u128) -> LivePeer {
    live_peer(id, 1, NodeCapabilities::TASK_EXECUTION)
}

#[tokio::test]
async fn resident_hosts_includes_local_when_hosting_and_capable() {
    let handle = placement_capable_handle().await;
    handle.set_resident_hosting(true);
    let hosts = handle.resident_hosts();
    assert_eq!(hosts.as_slice(), &[(handle.local_id(), handle.local_generation())]);
    assert!(!hosts.degraded());
}

#[tokio::test]
async fn resident_hosts_excludes_local_when_not_hosting() {
    let handle = placement_capable_handle().await;
    let hosts = handle.resident_hosts();
    assert!(hosts.is_empty());
    assert!(hosts.degraded());
}

#[tokio::test]
async fn resident_hosts_filters_peers_by_full_eligibility_and_sorts_by_node_id() {
    let handle = placement_capable_handle().await;
    handle.set_resident_hosting(true);
    let eligible_a = eligible_peer(200);
    let eligible_b = eligible_peer(50);
    let not_accepting = LivePeer {
        accepting: false,
        ..eligible_peer(300)
    };
    let no_execution_capability = LivePeer {
        capabilities: NodeCapabilities::PUBLIC_CONNECTIONS,
        ..eligible_peer(400)
    };
    let not_hosting = LivePeer {
        resident_hosting: false,
        ..eligible_peer(500)
    };
    update_test_members(
        &handle,
        &[
            eligible_a.clone(),
            eligible_b.clone(),
            not_accepting,
            no_execution_capability,
            not_hosting,
        ],
    );
    let hosts = handle.resident_hosts();
    let mut expected = vec![
        (handle.local_id(), handle.local_generation()),
        (eligible_a.id, eligible_a.generation),
        (eligible_b.id, eligible_b.generation),
    ];
    expected.sort_unstable_by_key(|(node, _)| *node);
    assert_eq!(hosts.as_slice(), expected.as_slice());
    assert!(hosts.as_slice().is_sorted_by_key(|(node, _)| *node));
    assert!(!hosts.degraded());
}

#[tokio::test]
async fn hrw_winner_over_resident_hosts_is_deterministic_and_within_candidates() {
    let handle = placement_capable_handle().await;
    handle.set_resident_hosting(true);
    update_test_members(&handle, &[eligible_peer(11), eligible_peer(22)]);
    let hosts = handle.resident_hosts();
    let nodes: Vec<NodeId> = hosts.as_slice().iter().map(|(node, _)| *node).collect();
    let key = placement::key_digest("resident", "room-1");
    let first = placement::hrw_winner(key, &nodes);
    let second = placement::hrw_winner(key, &nodes);
    assert_eq!(first, second);
    assert!(first.is_some_and(|winner| nodes.contains(&winner)));
}

#[tokio::test]
async fn pinned_resolve_over_resident_hosts_finds_local_incarnation() {
    let handle = placement_capable_handle().await;
    handle.set_resident_hosting(true);
    let hosts = handle.resident_hosts();
    let tag = placement::pinned_tag(handle.local_id(), handle.local_generation());
    assert_eq!(
        placement::pinned_resolve(tag, hosts.as_slice()),
        Some(handle.local_id())
    );
}

#[tokio::test]
async fn pinned_resolve_loses_incarnation_once_local_stops_hosting() {
    let handle = placement_capable_handle().await;
    handle.set_resident_hosting(true);
    let tag = placement::pinned_tag(handle.local_id(), handle.local_generation());
    handle.set_resident_hosting(false);
    let hosts = handle.resident_hosts();
    assert_eq!(placement::pinned_resolve(tag, hosts.as_slice()), None);
}

#[tokio::test]
async fn resident_hosting_gossip_gap_excludes_peer_without_dropping_others() {
    let handle = placement_capable_handle().await;
    handle.set_resident_hosting(true);
    let upgraded_peer = eligible_peer(60);
    let old_version_peer = LivePeer {
        // 模拟旧版本进程不发 resident_hosting kv 时 parse_live_peer 产出的默认值。
        resident_hosting: false,
        ..eligible_peer(70)
    };
    update_test_members(&handle, &[upgraded_peer.clone(), old_version_peer]);
    let hosts = handle.resident_hosts();
    let mut expected = vec![
        (handle.local_id(), handle.local_generation()),
        (upgraded_peer.id, upgraded_peer.generation),
    ];
    expected.sort_unstable_by_key(|(node, _)| *node);
    assert_eq!(hosts.as_slice(), expected.as_slice());
}
