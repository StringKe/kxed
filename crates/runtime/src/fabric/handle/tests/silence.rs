use super::*;

async fn hosting_handle(quorum: u16) -> FabricHandle {
    let mut config = FabricSettings::with_ephemeral_ports().expect("silence config");
    config.capabilities =
        ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::PUBLIC_CONNECTIONS;
    config.placement_quorum = quorum;
    let handle = boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("silence fabric");
    handle.set_resident_hosting(true);
    handle
}

/// 模拟 mesh tick：每秒一次探针（只给 `heard`）并重算报告，tick 间隔保持在 TTL 内，不触发本机停顿判据。
async fn tick_for(handle: &FabricHandle, heard: &[NodeId], duration: Duration) {
    let mut elapsed = Duration::ZERO;
    while elapsed < duration {
        tokio::time::advance(Duration::from_secs(1)).await;
        elapsed += Duration::from_secs(1);
        for node in heard {
            handle.record_test_placement_view(*node, 0);
        }
        handle.observe_placement_silence(&handle.inner.members.load());
    }
}

fn candidates(handle: &FabricHandle) -> Vec<NodeId> {
    let hosts = handle.resident_hosts();
    hosts.as_slice().iter().map(|(node, _)| *node).collect()
}

#[tokio::test]
async fn a_silent_member_leaves_the_candidates_only_once_a_quorum_reports_it() {
    let handle = hosting_handle(2).await;
    let heard = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    let silent = live_peer(30, 1, ProcessCapabilities::TASK_EXECUTION);
    update_test_members(&handle, &[heard.clone(), silent.clone()]);
    tokio::time::pause();
    handle.observe_placement_silence(&handle.inner.members.load());
    tick_for(&handle, &[heard.id], PLACEMENT_PROBE_SILENCE).await;
    assert!(
        handle.placement_silent_reports().is_empty(),
        "未满时限不得报告"
    );

    tick_for(&handle, &[heard.id], Duration::from_secs(1)).await;
    assert_eq!(handle.placement_silent_reports(), [silent.id]);
    assert!(
        candidates(&handle).contains(&silent.id),
        "单个报告者不足 quorum"
    );
    let before = handle.local_projection_digest();

    update_test_members(&handle, &[reporting(&heard, &[silent.id]), silent.clone()]);
    handle.observe_placement_silence(&handle.inner.members.load());
    let hosts = handle.resident_hosts();
    assert_eq!(hosts.excluded(), [silent.id]);
    assert!(!candidates(&handle).contains(&silent.id));
    assert!(candidates(&handle).contains(&handle.local_id()));
    assert_ne!(
        handle.local_projection_digest(),
        before,
        "排除集必须进入视图指纹"
    );
    assert!(
        handle
            .render_metrics()
            .contains("kxed_fabric_placement_excluded_peers 1\n")
    );
    tokio::time::resume();
    handle.shutdown().await;
}

#[tokio::test]
async fn a_report_clears_only_after_a_ttl_of_continuous_probes() {
    let handle = hosting_handle(2).await;
    let peer = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    update_test_members(&handle, std::slice::from_ref(&peer));
    tokio::time::pause();
    handle.observe_placement_silence(&handle.inner.members.load());
    tick_for(
        &handle,
        &[],
        PLACEMENT_PROBE_SILENCE + Duration::from_secs(1),
    )
    .await;
    assert_eq!(handle.placement_silent_reports(), [peer.id]);

    handle.record_test_placement_view(peer.id, 0);
    for step in [Duration::from_secs(2), Duration::from_millis(1100)] {
        tokio::time::advance(step).await;
        handle.observe_placement_silence(&handle.inner.members.load());
    }
    handle.record_test_placement_view(peer.id, 0);
    handle.observe_placement_silence(&handle.inner.members.load());
    assert_eq!(
        handle.placement_silent_reports(),
        [peer.id],
        "中间断过一个 TTL，恢复要重新计时"
    );

    tick_for(
        &handle,
        &[peer.id],
        PLACEMENT_PROBE_TTL - Duration::from_secs(1),
    )
    .await;
    assert_eq!(handle.placement_silent_reports(), [peer.id]);
    tick_for(&handle, &[peer.id], Duration::from_secs(1)).await;
    assert!(handle.placement_silent_reports().is_empty());
    tokio::time::resume();
    handle.shutdown().await;
}

#[tokio::test]
async fn sparse_probes_never_clear_a_report() {
    let handle = hosting_handle(2).await;
    let peer = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    update_test_members(&handle, std::slice::from_ref(&peer));
    tokio::time::pause();
    handle.observe_placement_silence(&handle.inner.members.load());
    tick_for(
        &handle,
        &[],
        PLACEMENT_PROBE_SILENCE + Duration::from_secs(1),
    )
    .await;
    for _ in 0..5 {
        handle.record_test_placement_view(peer.id, 0);
        for _ in 0..2 {
            tokio::time::advance(Duration::from_secs(1)).await;
            handle.observe_placement_silence(&handle.inner.members.load());
        }
    }
    assert_eq!(
        handle.placement_silent_reports(),
        [peer.id],
        "两秒一帧不算连续到达"
    );
    tokio::time::resume();
    handle.shutdown().await;
}

#[tokio::test]
async fn a_stalled_local_tick_does_not_blame_its_peers() {
    let handle = hosting_handle(2).await;
    let peer = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    update_test_members(&handle, std::slice::from_ref(&peer));
    tokio::time::pause();
    handle.observe_placement_silence(&handle.inner.members.load());
    tokio::time::advance(PLACEMENT_PROBE_SILENCE * 2).await;
    handle.observe_placement_silence(&handle.inner.members.load());
    assert!(handle.placement_silent_reports().is_empty());
    // 后台 mesh tick 共用同一份记账，也可能先判到这次停顿，只能断言至少一次。
    let stalls = handle
        .render_metrics()
        .lines()
        .find_map(|line| line.strip_prefix("kxed_fabric_mesh_tick_stall_total "))
        .and_then(|value| value.parse::<u64>().ok());
    assert!(stalls.is_some_and(|count| count >= 1), "{stalls:?}");
    tick_for(
        &handle,
        &[],
        PLACEMENT_PROBE_SILENCE + Duration::from_secs(1),
    )
    .await;
    assert_eq!(handle.placement_silent_reports(), [peer.id]);
    tokio::time::resume();
    handle.shutdown().await;
}

/// 自报、报告已离开的成员、已离开的报告者都不计数；本机同样可以被多数派排除。
#[tokio::test]
async fn only_current_members_count_as_reporters_and_subjects() {
    let handle = hosting_handle(2).await;
    let local = handle.local_id();
    let first = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    let second = live_peer(30, 1, ProcessCapabilities::TASK_EXECUTION);
    let departed = NodeId(40);
    update_test_members(
        &handle,
        &[
            reporting(&first, &[first.id, departed]),
            reporting(&second, &[first.id, departed]),
        ],
    );
    assert!(handle.resident_hosts().excluded().is_empty());

    let mut subjects = vec![first.id, local];
    subjects.sort_unstable();
    update_test_members(
        &handle,
        &[reporting(&first, &[local]), reporting(&second, &subjects)],
    );
    let hosts = handle.resident_hosts();
    assert_eq!(hosts.excluded(), [local]);
    assert!(!candidates(&handle).contains(&local));
    assert!(candidates(&handle).contains(&first.id));
    handle.shutdown().await;
}

/// 隔离的 X 与一条尚未撤销报告的抖动链路叠加时三方互相报告，报告图对称，一个都不排除而不是排空候选集；
/// 抖动链路的报告撤销后只剩 X 被排除。
#[tokio::test]
async fn a_symmetric_report_graph_does_not_empty_the_candidates() {
    let handle = hosting_handle(2).await;
    let local = handle.local_id();
    let flaky = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    let isolated = live_peer(30, 1, ProcessCapabilities::TASK_EXECUTION);
    update_test_members(&handle, &[flaky.clone(), isolated.clone()]);
    tokio::time::pause();
    handle.observe_placement_silence(&handle.inner.members.load());
    tick_for(
        &handle,
        &[],
        PLACEMENT_PROBE_SILENCE + Duration::from_secs(1),
    )
    .await;
    assert_eq!(handle.placement_silent_reports(), [flaky.id, isolated.id]);

    let mut everyone_but_isolated = vec![local, flaky.id];
    everyone_but_isolated.sort_unstable();
    let mut everyone_but_flaky = vec![local, isolated.id];
    everyone_but_flaky.sort_unstable();
    update_test_members(
        &handle,
        &[
            reporting(&flaky, &everyone_but_flaky),
            reporting(&isolated, &everyone_but_isolated),
        ],
    );
    let hosts = handle.resident_hosts();
    assert!(hosts.excluded().is_empty(), "{:?}", hosts.excluded());
    assert_eq!(candidates(&handle).len(), 3);

    tick_for(
        &handle,
        &[flaky.id],
        PLACEMENT_PROBE_TTL + Duration::from_secs(1),
    )
    .await;
    assert_eq!(handle.placement_silent_reports(), [isolated.id]);
    update_test_members(
        &handle,
        &[
            reporting(&flaky, &[isolated.id]),
            reporting(&isolated, &everyone_but_isolated),
        ],
    );
    assert_eq!(handle.resident_hosts().excluded(), [isolated.id]);
    assert!(candidates(&handle).contains(&local));
    assert!(candidates(&handle).contains(&flaky.id));
    tokio::time::resume();
    handle.shutdown().await;
}

/// N=5 时隔离的 X、Y 先被剥离并剔除其选票，本机对 B 的单份滞留报告不足以排除 B。
#[tokio::test]
async fn the_isolated_layer_is_peeled_before_its_votes_count() {
    let handle = hosting_handle(3).await;
    let local = handle.local_id();
    let [b, c, x, y] =
        [20, 30, 40, 50].map(|id| live_peer(id, 1, ProcessCapabilities::TASK_EXECUTION));
    update_test_members(&handle, &[b.clone(), c.clone(), x.clone(), y.clone()]);
    tokio::time::pause();
    handle.observe_placement_silence(&handle.inner.members.load());
    tick_for(
        &handle,
        &[c.id],
        PLACEMENT_PROBE_SILENCE + Duration::from_secs(1),
    )
    .await;
    assert_eq!(handle.placement_silent_reports(), [b.id, x.id, y.id]);

    let others = |peer: &LivePeer| {
        let mut all = vec![local, b.id, c.id, x.id, y.id];
        all.retain(|node| *node != peer.id);
        all.sort_unstable();
        all
    };
    update_test_members(
        &handle,
        &[
            reporting(&b, &[x.id, y.id]),
            reporting(&c, &[x.id, y.id]),
            reporting(&x, &others(&x)),
            reporting(&y, &others(&y)),
        ],
    );
    assert_eq!(handle.resident_hosts().excluded(), [x.id, y.id]);
    assert!(candidates(&handle).contains(&b.id));
    tokio::time::resume();
    handle.shutdown().await;
}

/// 不 hosting 的成员不进排除集，它不是任何 key 的前任；quorum 为 1 时本机一票不能排除任何成员。
#[tokio::test]
async fn non_hosting_members_and_a_single_vote_never_exclude() {
    let handle = hosting_handle(2).await;
    let isolated = live_peer(20, 1, ProcessCapabilities::TASK_EXECUTION);
    let second = live_peer(30, 1, ProcessCapabilities::TASK_EXECUTION);
    let gateway = LivePeer {
        resident_hosting: false,
        ..live_peer(50, 1, ProcessCapabilities::TASK_EXECUTION)
    };
    update_test_members(
        &handle,
        &[
            reporting(&isolated, &[second.id]),
            reporting(&second, &[isolated.id, gateway.id]),
            reporting(&gateway, &[isolated.id]),
            reporting(
                &live_peer(40, 1, ProcessCapabilities::TASK_EXECUTION),
                &[isolated.id, gateway.id],
            ),
        ],
    );
    assert_eq!(
        handle.resident_hosts().excluded(),
        [isolated.id],
        "gateway 同样满 quorum，但不 hosting"
    );

    let single = hosting_handle(1).await;
    update_test_members(&single, std::slice::from_ref(&isolated));
    tokio::time::pause();
    single.observe_placement_silence(&single.inner.members.load());
    tick_for(
        &single,
        &[],
        PLACEMENT_PROBE_SILENCE + Duration::from_secs(1),
    )
    .await;
    assert_eq!(single.placement_silent_reports(), [isolated.id]);
    assert!(single.resident_hosts().excluded().is_empty());
    tokio::time::resume();
    single.shutdown().await;
    handle.shutdown().await;
}
