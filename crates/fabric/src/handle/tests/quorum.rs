async fn hosting_handle_with_quorum(quorum: u16) -> FabricHandle {
    let mut config = FabricConfig::with_ephemeral_ports().expect("quorum config");
    config.capabilities = NodeCapabilities::TASK_EXECUTION | NodeCapabilities::PUBLIC_CONNECTIONS;
    config.placement_quorum = quorum;
    let handle = boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("quorum fabric");
    handle.set_resident_hosting(true);
    handle
}

fn agreeing_peer(handle: &FabricHandle, id: u128) -> LivePeer {
    LivePeer {
        placement_view: Some(handle.local_projection_digest()),
        ..live_peer(id, 1, NodeCapabilities::TASK_EXECUTION)
    }
}

#[tokio::test]
async fn quorum_of_one_holds_for_a_lone_process() {
    let handle = hosting_handle_with_quorum(1).await;
    let hosts = handle.resident_hosts();
    assert!(!hosts.degraded());
    assert_eq!(hosts.agreement().agreeing, 1);
}

#[tokio::test]
async fn lone_process_is_degraded_below_quorum() {
    let handle = hosting_handle_with_quorum(2).await;
    let hosts = handle.resident_hosts();
    assert_eq!(hosts.len(), 1, "本机仍是候选，但不得放置");
    assert_eq!(hosts.degraded_reason(), Some(DegradedReason::Quorum));
    assert!(!handle.placement_agreement().holds());
}

#[tokio::test]
async fn peers_only_count_when_they_publish_the_same_projection() {
    let handle = hosting_handle_with_quorum(2).await;
    // 先注入不带指纹的对端，让本机投影包含它们，再用这份投影的指纹回填。
    let stale = live_peer(20, 1, NodeCapabilities::TASK_EXECUTION);
    let missing = live_peer(30, 1, NodeCapabilities::TASK_EXECUTION);
    update_test_members(&handle, &[stale.clone(), missing.clone()]);
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        Some(DegradedReason::Quorum),
        "对端没有发布指纹时不计入 quorum"
    );
    let disagreeing = LivePeer {
        placement_view: Some(handle.local_projection_digest() ^ 1),
        ..stale.clone()
    };
    update_test_members(&handle, &[disagreeing, missing.clone()]);
    assert_eq!(handle.resident_hosts().degraded_reason(), Some(DegradedReason::Quorum));
    let agreeing = agreeing_peer(&handle, 20);
    update_test_members(&handle, &[agreeing, missing]);
    let hosts = handle.resident_hosts();
    assert!(!hosts.degraded(), "{:?}", hosts.agreement());
    assert_eq!(hosts.agreement().agreeing, 2);
    assert_eq!(hosts.len(), 3);
}

#[tokio::test]
async fn projection_digest_ignores_load_but_tracks_placement_facts() {
    let handle = hosting_handle_with_quorum(2).await;
    let peer = live_peer(40, 1, NodeCapabilities::TASK_EXECUTION);
    update_test_members(&handle, std::slice::from_ref(&peer));
    let before = handle.local_projection_digest();
    update_test_members(
        &handle,
        &[LivePeer {
            queue_depth: 99,
            conn_count: 99,
            ..peer.clone()
        }],
    );
    assert_eq!(handle.local_projection_digest(), before);
    update_test_members(
        &handle,
        &[LivePeer {
            resident_hosting: false,
            ..peer
        }],
    );
    assert_ne!(handle.local_projection_digest(), before);
    handle.set_resident_hosting(false);
    let local_flip = handle.local_projection_digest();
    assert_ne!(local_flip, before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_real_processes_converge_on_one_projection_and_meet_quorum() {
    let mut first_config = FabricConfig::with_ephemeral_ports().unwrap();
    first_config.placement_quorum = 2;
    let first = FabricHandle::boot(first_config, CountingHandler::new())
        .await
        .unwrap();
    first.set_resident_hosting(true);
    let mut second_config = FabricConfig::with_ephemeral_ports().unwrap();
    second_config.seeds = vec![first.gossip_advertise().unwrap().to_string()];
    second_config.placement_quorum = 2;
    let second = FabricHandle::boot(second_config, CountingHandler::new())
        .await
        .unwrap();
    second.set_resident_hosting(true);
    assert!(!first.placement_agreement().holds());

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let a = first.placement_agreement();
            let b = second.placement_agreement();
            if a.holds() && b.holds() && a.view == b.view {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("two processes never agreed on one placement view");
    assert!(!first.resident_hosts().degraded());
    assert!(!second.resident_hosts().degraded());

    // 一方退出后另一方失去 quorum：视图指纹自然变化，对端不再一致。
    second.shutdown().await;
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if first.resident_hosts().degraded_reason() == Some(DegradedReason::Quorum) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("surviving process must fall back to degraded once it is alone");
    first.shutdown().await;
}

/// 配置层只看得到本机 seeds，比不了实际规模。运行期发现 quorum 已经不是多数派
/// 时必须有可观测信号，否则 5+5 对称分区会在两侧各选出一个 owner 而无人知情。
#[tokio::test]
async fn quorum_below_half_of_the_live_nodes_is_reported() {
    let handle = hosting_handle_with_quorum(1).await;
    assert!(!handle.placement_quorum_undersized());
    assert_eq!(
        handle
            .metrics()
            .placement_quorum_undersized
            .load(Ordering::Relaxed),
        0
    );

    let peers: Vec<LivePeer> = (20..24)
        .map(|id| live_peer(id, 1, NodeCapabilities::TASK_EXECUTION))
        .collect();
    update_test_members(&handle, &peers);
    assert_eq!(handle.placement_quorum(), 1);
    assert!(handle.placement_quorum_undersized());
    assert_eq!(
        handle
            .metrics()
            .placement_quorum_undersized
            .load(Ordering::Relaxed),
        1
    );

    update_test_members(&handle, &[]);
    assert!(!handle.placement_quorum_undersized());
}

#[tokio::test]
async fn a_majority_quorum_is_never_reported_as_undersized() {
    let handle = hosting_handle_with_quorum(3).await;
    let peers: Vec<LivePeer> = (20..24)
        .map(|id| live_peer(id, 1, NodeCapabilities::TASK_EXECUTION))
        .collect();
    update_test_members(&handle, &peers);
    assert!(!handle.placement_quorum_undersized());
}

/// `fabric.seeds` 为空却被别的进程当 seed 的进程也在集群里。`in_cluster()`
/// 一旦观察到远端成员就永久成立，上层不得再走单进程捷径。
#[tokio::test]
async fn in_cluster_latches_once_a_remote_member_is_observed() {
    let handle = hosting_handle_with_quorum(1).await;
    assert!(!handle.is_clustered());
    assert!(!handle.in_cluster());

    update_test_members(
        &handle,
        &[live_peer(20, 1, NodeCapabilities::TASK_EXECUTION)],
    );
    assert!(handle.in_cluster());
    assert!(!handle.is_clustered(), "seeds 仍为空");

    update_test_members(&handle, &[]);
    assert!(
        handle.in_cluster(),
        "对端离开后不得退回单进程判定，否则接管门控会被永久关掉"
    );
}

/// seeds 非空的进程在观察到任何对端之前就必须按集群处理。
#[tokio::test]
async fn in_cluster_is_true_from_configuration_alone() {
    let mut config = FabricConfig::with_ephemeral_ports().expect("cluster config");
    config.seeds = vec!["127.0.0.1:1".to_string()];
    config.placement_quorum = 2;
    let handle = boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("clustered fabric");
    assert!(handle.is_clustered());
    assert!(handle.in_cluster());
}
