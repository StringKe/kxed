use super::*;

use crate::fabric::placement;

async fn placement_capable_handle() -> FabricHandle {
    local_with_capabilities(
        ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::PUBLIC_CONNECTIONS,
        Arc::new(EchoHandler),
    )
    .await
}

fn eligible_peer(id: u128) -> LivePeer {
    live_peer(id, 1, ProcessCapabilities::TASK_EXECUTION)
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
    assert!(!hosts.is_degraded());
}

#[tokio::test]
async fn resident_hosts_excludes_local_when_not_hosting() {
    let handle = placement_capable_handle().await;
    let hosts = handle.resident_hosts();
    assert!(hosts.is_empty());
    assert!(hosts.is_degraded());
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
        capabilities: ProcessCapabilities::PUBLIC_CONNECTIONS,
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
    assert_eq!(
        hosts.degraded_reason(),
        Some(DegradedReason::QuorumUndersized)
    );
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

/// 显式 `fabric.node_id` + `fabric.generation` 是「重启不重排实体归属」的唯一依据；两者缺一都回到 `fresh_id()`，Resident 侧据此告警。
#[tokio::test]
async fn explicit_identity_is_reported_only_when_both_halves_are_configured() {
    let handle = placement_capable_handle().await;
    assert!(!handle.has_explicit_identity());

    let mut config = FabricSettings::from_vars(|key| match key {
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
async fn resident_hosting_gossip_gap_excludes_peer_without_dropping_others() {
    let handle = placement_capable_handle().await;
    handle.set_resident_hosting(true);
    let upgraded_peer = eligible_peer(60);
    let non_hosting_peer = LivePeer {
        resident_hosting: false,
        ..eligible_peer(70)
    };
    update_test_members(&handle, &[upgraded_peer.clone(), non_hosting_peer]);
    let hosts = handle.resident_hosts();
    let mut expected = vec![
        (handle.local_id(), handle.local_generation()),
        (upgraded_peer.id, upgraded_peer.generation),
    ];
    expected.sort_unstable_by_key(|(node, _)| *node);
    assert_eq!(hosts.as_slice(), expected.as_slice());
}
