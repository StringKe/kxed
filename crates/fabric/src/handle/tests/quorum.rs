use super::*;

async fn hosting_handle_with_quorum(quorum: u16) -> FabricHandle {
    let mut config = FabricSettings::with_ephemeral_ports().expect("quorum config");
    config.capabilities =
        ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::PUBLIC_CONNECTIONS;
    config.placement_quorum = quorum;
    let handle = boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("quorum fabric");
    handle.set_resident_hosting(true);
    handle
}

/// 让每个 peer 经探针证实本机当前指纹，等价于一轮成功的 mesh 定向推送。
fn confirm_local_view(handle: &FabricHandle, peers: &[LivePeer]) {
    let view = handle.local_projection_digest();
    for peer in peers {
        handle.record_test_placement_view(peer.id, view);
    }
}

#[tokio::test]
async fn quorum_of_one_holds_for_a_lone_process() {
    let handle = hosting_handle_with_quorum(1).await;
    let hosts = handle.resident_hosts();
    assert!(!hosts.is_degraded());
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
async fn peers_only_count_when_they_confirm_the_same_projection() {
    let handle = hosting_handle_with_quorum(2).await;
    let stale = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    let missing = live_peer(30, 1, ProcessCapabilities::TASK_EXECUTION);
    update_test_members(&handle, &[stale.clone(), missing.clone()]);
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        Some(DegradedReason::Quorum),
        "对端没有证实指纹时不计入 quorum"
    );
    let gossiped = LivePeer {
        placement_view: Some(handle.local_projection_digest()),
        ..stale.clone()
    };
    update_test_members(&handle, &[gossiped, missing.clone()]);
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        Some(DegradedReason::Quorum),
        "gossip kv 副本没有时效上界，本身不参与计数"
    );
    handle.record_test_placement_view(stale.id, handle.local_projection_digest() ^ 1);
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        Some(DegradedReason::Quorum)
    );
    confirm_local_view(&handle, &[stale]);
    let hosts = handle.resident_hosts();
    assert!(!hosts.is_degraded(), "{:?}", hosts.agreement());
    assert_eq!(hosts.agreement().agreeing, 2);
    assert_eq!(hosts.len(), 3);
}

/// 陈旧的探针必须失效：落后进程用一份过期副本凑满 quorum，同时领先进程用新副本
/// 凑满另一个 quorum，两个「多数派」就会在不同候选集上各算一次 HRW。
#[tokio::test]
async fn a_stale_placement_view_stops_counting_toward_quorum() {
    let handle = hosting_handle_with_quorum(2).await;
    let peer = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    update_test_members(&handle, std::slice::from_ref(&peer));
    confirm_local_view(&handle, std::slice::from_ref(&peer));
    assert!(!handle.resident_hosts().is_degraded());
    assert_eq!(handle.resident_hosts().agreement().agreeing, 2);

    tokio::time::pause();
    tokio::time::advance(PLACEMENT_PROBE_TTL + Duration::from_secs(1)).await;
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        Some(DegradedReason::Quorum),
        "过期的放置视图不得计入 agreeing"
    );

    confirm_local_view(&handle, std::slice::from_ref(&peer));
    assert!(
        !handle.resident_hosts().is_degraded(),
        "重新证实后同一个对端立刻恢复计数"
    );
}

#[tokio::test]
async fn projection_digest_ignores_load_but_tracks_placement_facts() {
    let handle = hosting_handle_with_quorum(2).await;
    let peer = live_peer(40, 1, ProcessCapabilities::TASK_EXECUTION);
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
    let mut first_config = FabricSettings::with_ephemeral_ports().unwrap();
    first_config.placement_quorum = 2;
    let first = FabricHandle::boot(first_config, CountingHandler::new())
        .await
        .unwrap();
    first.set_resident_hosting(true);
    let mut second_config = FabricSettings::with_ephemeral_ports().unwrap();
    second_config.seeds = vec![first.gossip_advertise().unwrap().to_string()];
    second_config.placement_quorum = 2;
    let second = FabricHandle::boot(second_config, CountingHandler::new())
        .await
        .unwrap();
    second.set_resident_hosting(true);
    assert!(!first.placement_agreement().holds());

    tokio::time::timeout(EVENT_LIMIT, async {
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
    assert!(!first.resident_hosts().is_degraded());
    assert!(!second.resident_hosts().is_degraded());

    // 一方退出后另一方失去 quorum：视图指纹自然变化，对端不再一致。
    second.shutdown().await;
    tokio::time::timeout(EVENT_LIMIT, async {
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
    assert!(!handle.is_placement_quorum_undersized());
    assert_eq!(
        handle
            .metrics()
            .placement_quorum_undersized
            .load(Ordering::Relaxed),
        0
    );

    let peers: Vec<LivePeer> = (20..24)
        .map(|id| live_peer(id, 1, ProcessCapabilities::TASK_EXECUTION))
        .collect();
    update_test_members(&handle, &peers);
    assert_eq!(handle.placement_quorum(), 1);
    assert!(handle.is_placement_quorum_undersized());
    assert_eq!(
        handle
            .metrics()
            .placement_quorum_undersized
            .load(Ordering::Relaxed),
        1
    );

    update_test_members(&handle, &[]);
    assert!(
        handle.is_placement_quorum_undersized(),
        "分区后本侧规模缩小，告警不得在最危险的时刻归零"
    );

    handle.reset_peak_live_nodes();
    update_test_members(&handle, &[]);
    assert!(
        !handle.is_placement_quorum_undersized(),
        "缩容后显式复位才回落"
    );
}

#[tokio::test]
async fn a_majority_quorum_is_never_reported_as_undersized() {
    let handle = hosting_handle_with_quorum(3).await;
    let peers: Vec<LivePeer> = (20..24)
        .map(|id| live_peer(id, 1, ProcessCapabilities::TASK_EXECUTION))
        .collect();
    update_test_members(&handle, &peers);
    assert!(!handle.is_placement_quorum_undersized());
}

/// `fabric.seeds` 为空却被别的进程当 seed 的进程也在集群里。`is_in_cluster()`
/// 一旦观察到远端成员就永久成立，上层不得再走单进程捷径。
#[tokio::test]
async fn in_cluster_latches_once_a_remote_member_is_observed() {
    let handle = hosting_handle_with_quorum(1).await;
    assert!(!handle.is_clustered());
    assert!(!handle.is_in_cluster());

    update_test_members(
        &handle,
        &[live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION)],
    );
    assert!(handle.is_in_cluster());
    assert!(!handle.is_clustered(), "seeds 仍为空");

    update_test_members(&handle, &[]);
    assert!(
        handle.is_in_cluster(),
        "对端离开后不得退回单进程判定，否则接管门控会被永久关掉"
    );
}

/// seeds 非空的进程在观察到任何对端之前就必须按集群处理。
#[tokio::test]
async fn in_cluster_is_true_from_configuration_alone() {
    let mut config = FabricSettings::with_ephemeral_ports().expect("cluster config");
    config.seeds = vec!["127.0.0.1:1".to_string()];
    config.placement_quorum = 2;
    let handle = boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("clustered fabric");
    assert!(handle.is_clustered());
    assert!(handle.is_in_cluster());
}

/// undersized 持续超过 grace 才 fail-closed：滚动扩容与冷启动会正常经过
/// undersized，无 grace 的直接关闭会把每次扩容都变成一次放置中断。
#[tokio::test(start_paused = true)]
async fn a_persistently_undersized_quorum_fails_placement_closed() {
    let handle = hosting_handle_with_quorum(1).await;
    let peers: Vec<LivePeer> = (20..24)
        .map(|id| live_peer(id, 1, ProcessCapabilities::TASK_EXECUTION))
        .collect();
    update_test_members(&handle, &peers);
    assert!(handle.is_placement_quorum_undersized());
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        None,
        "grace 之内不得因为扩容中途的 undersized 关闭放置面"
    );

    tokio::time::advance(QUORUM_UNDERSIZED_GRACE + Duration::from_secs(1)).await;
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        Some(DegradedReason::QuorumUndersized)
    );

    update_test_members(&handle, &[]);
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        None,
        "当前规模不再 undersized 时放置立刻恢复，不需要人工复位高水位"
    );
    assert!(
        handle.is_placement_quorum_undersized(),
        "告警仍按高水位口径亮着，分区的少数派一侧不得熄灯"
    );
}

/// `accepting` 参与 `local_projection_digest`：一次依赖探测把它翻假，全集群的
/// 指纹都会在 gossip 收敛期内变化。这条锁定该事实，避免将来无声改动。
#[tokio::test]
async fn accepting_participates_in_the_local_projection_digest() {
    let accepting = Arc::new(AtomicBool::new(true));
    let flag = accepting.clone();
    let mut config = FabricSettings::with_ephemeral_ports().expect("digest config");
    config.capabilities =
        ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::PUBLIC_CONNECTIONS;
    let handle = boot_inner(
        config,
        Arc::new(EchoHandler),
        false,
        Arc::new(move || flag.load(Ordering::Acquire)),
    )
    .await
    .expect("digest fabric");
    handle.set_resident_hosting(true);

    let while_accepting = handle.local_projection_digest();
    accepting.store(false, Ordering::Release);
    assert_ne!(handle.local_projection_digest(), while_accepting);
    accepting.store(true, Ordering::Release);
    assert_eq!(handle.local_projection_digest(), while_accepting);
}

/// 高水位不会自动衰减，fail-closed 必须跟着当前规模走：否则滚动扩容的一次瞬时
/// 峰值会把放置面永久关死，只能靠人工复位才能恢复。
#[tokio::test(start_paused = true)]
async fn a_transient_surge_never_closes_placement_for_good() {
    let handle = hosting_handle_with_quorum(2).await;
    let surge: Vec<LivePeer> = (20..25)
        .map(|id| live_peer(id, 1, ProcessCapabilities::TASK_EXECUTION))
        .collect();
    update_test_members(&handle, &surge);
    assert!(
        handle.is_placement_quorum_undersized(),
        "surge 期间告警必须亮"
    );

    tokio::time::advance(QUORUM_UNDERSIZED_GRACE / 2).await;
    let settled = &surge[..2];
    update_test_members(&handle, settled);
    confirm_local_view(&handle, settled);
    assert_eq!(handle.resident_hosts().degraded_reason(), None);

    tokio::time::advance(QUORUM_UNDERSIZED_GRACE * 2).await;
    confirm_local_view(&handle, settled);
    assert_eq!(
        handle.resident_hosts().degraded_reason(),
        None,
        "峰值退去之后不得再按高水位 fail-closed"
    );
}
