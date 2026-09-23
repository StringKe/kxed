use super::*;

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
    assert_eq!(
        hosts.as_slice(),
        &[(handle.local_id(), handle.local_generation())]
    );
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
async fn is_clustered_is_false_for_a_seedless_single_process() {
    let handle = placement_capable_handle().await;
    assert!(!handle.is_clustered());
}

#[tokio::test]
async fn is_clustered_reports_seeded_boot_even_without_network() {
    // allow_network=false 时 seeds 只决定 clustered 标志，不发起拨号；
    // 用不可达地址证明该判定不依赖对端真的在线。
    let mut config = FabricConfig::with_ephemeral_ports().expect("seeds config");
    config.seeds = vec!["127.0.0.1:9".to_string()];
    config.placement_quorum = 2;
    let handle = boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("seeded fabric");
    assert!(handle.is_clustered());
}

/// 显式 `fabric.node_id` + `fabric.generation` 是「重启不重排实体归属」的唯一
/// 依据；两者缺一都回到 `fresh_id()`，Resident 侧据此告警。
#[tokio::test]
async fn explicit_identity_is_reported_only_when_both_halves_are_configured() {
    let handle = placement_capable_handle().await;
    assert!(!handle.has_explicit_identity());

    let mut config = FabricConfig::from_vars(|key| match key {
        "NODE_ID" => Some("00000000000000000000000000000042".to_string()),
        "GENERATION" => Some("7".to_string()),
        _ => None,
    })
    .expect("explicit identity config");
    config.cluster_bind = "127.0.0.1:0".parse().unwrap();
    config.gossip_bind = "127.0.0.1:0".parse().unwrap();
    config.cluster_advertise = config.cluster_bind;
    config.gossip_advertise = config.gossip_bind;
    let pinned = boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("pinned fabric");
    assert!(pinned.has_explicit_identity());
    assert_eq!(pinned.local_id(), NodeId(0x42));
    assert_eq!(pinned.local_generation(), 7);
}

#[tokio::test]
async fn pinned_resolve_round_trips_every_incarnation_in_a_multi_member_view() {
    let handle = placement_capable_handle().await;
    handle.set_resident_hosting(true);
    update_test_members(
        &handle,
        &[eligible_peer(300), eligible_peer(400), eligible_peer(500)],
    );
    let hosts = handle.resident_hosts();
    assert!(hosts.len() >= 4);
    for &(node, generation) in hosts.as_slice() {
        let tag = placement::pinned_tag(node, generation);
        assert_eq!(placement::pinned_resolve(tag, hosts.as_slice()), Some(node));
    }
}

#[tokio::test]
async fn pinned_resolve_fails_closed_for_a_tag_from_a_missing_incarnation() {
    let handle = placement_capable_handle().await;
    handle.set_resident_hosting(true);
    update_test_members(&handle, &[eligible_peer(300)]);
    let hosts = handle.resident_hosts();
    // tag 冲突或伪造 token 的后果合同：解析不到就 None，上层只得到 PageNotFound -> 重挂。
    let stranger = placement::pinned_tag(NodeId(999), 7);
    assert_ne!(
        stranger,
        placement::pinned_tag(handle.local_id(), handle.local_generation())
    );
    assert_eq!(placement::pinned_resolve(stranger, hosts.as_slice()), None);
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
