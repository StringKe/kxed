use super::*;

fn scheduler() -> ProcessCapabilities {
    ProcessCapabilities::TASK_EXECUTION | ProcessCapabilities::TASK_SCHEDULING
}

async fn handle_with(capabilities: ProcessCapabilities, hosting: bool) -> FabricHandle {
    let mut config = FabricSettings::with_ephemeral_ports().expect("scheduling config");
    config.capabilities = capabilities;
    config.placement_quorum = 2;
    let handle = boot_inner(config, Arc::new(EchoHandler), false, Arc::new(|| true))
        .await
        .expect("scheduling fabric");
    handle.set_resident_hosting(hosting);
    handle
}

fn scheduling_peer(id: u128) -> LivePeer {
    LivePeer {
        resident_hosting: false,
        ..live_peer(id, 1, scheduler())
    }
}

fn placement_schedulers(handle: &FabricHandle) -> Vec<NodeId> {
    handle.with_placement_schedulers(|nodes, _| nodes.to_vec())
}

fn sorted<const N: usize>(mut nodes: [NodeId; N]) -> [NodeId; N] {
    nodes.sort_unstable();
    nodes
}

/// 不 hosting 的 scheduler 按 quorum 报告退出 Cron 候选集并改变指纹；取消与模板扇出用的全量列表仍含它，它也不是任何 Resident key 的前任。
#[tokio::test]
async fn a_silent_scheduler_leaves_the_cron_candidates_once_a_quorum_reports_it() {
    let handle = handle_with(scheduler(), false).await;
    let local = handle.local_id();
    let [silent, first, second] = [20, 30, 40].map(scheduling_peer);
    update_test_members(
        &handle,
        &[
            silent.clone(),
            reporting(&first, &[silent.id]),
            second.clone(),
        ],
    );
    assert!(
        placement_schedulers(&handle).contains(&silent.id),
        "单个报告者不足 quorum"
    );
    let before = handle.local_projection_digest();

    update_test_members(
        &handle,
        &[
            silent.clone(),
            reporting(&first, &[silent.id]),
            reporting(&second, &[silent.id]),
        ],
    );
    assert_eq!(
        placement_schedulers(&handle),
        sorted([local, first.id, second.id])
    );
    assert!(handle.with_eligible_task_schedulers(|nodes| nodes.contains(&silent.id)));
    assert_ne!(
        handle.local_projection_digest(),
        before,
        "scheduling 排除集必须进入视图指纹"
    );
    assert!(handle.resident_hosts().excluded().is_empty());
    handle.observe_placement_silence(&handle.inner.members.load());
    assert!(
        handle
            .render_metrics()
            .contains("kxed_fabric_placement_excluded_peers 1\n")
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn a_reported_local_scheduler_leaves_its_own_cron_candidates() {
    let handle = handle_with(scheduler(), false).await;
    let local = handle.local_id();
    let [first, second] = [20, 30].map(scheduling_peer);
    update_test_members(
        &handle,
        &[reporting(&first, &[local]), reporting(&second, &[local])],
    );
    assert_eq!(placement_schedulers(&handle), [first.id, second.id]);
    assert!(handle.with_eligible_task_schedulers(|nodes| nodes.contains(&local)));
    handle.shutdown().await;
}

/// 两个角色各自截断：唯一的 scheduler 兼 hosting 被隔离时只退出 Resident 候选集，Cron 不被排空。
#[tokio::test]
async fn the_only_scheduler_is_excluded_from_hosting_alone() {
    let handle = handle_with(ProcessCapabilities::TASK_EXECUTION, true).await;
    let isolated = live_peer(20, 1, scheduler());
    let [first, second] = [30, 40].map(|id| live_peer(id, 1, ProcessCapabilities::TASK_EXECUTION));
    update_test_members(
        &handle,
        &[
            isolated.clone(),
            reporting(&first, &[isolated.id]),
            reporting(&second, &[isolated.id]),
        ],
    );
    assert_eq!(handle.resident_hosts().excluded(), [isolated.id]);
    assert_eq!(placement_schedulers(&handle), [isolated.id]);
    handle.shutdown().await;
}

/// 三个 scheduler 互相报告时分辨不出被隔离者，一个都不排除。
#[tokio::test]
async fn a_symmetric_scheduler_report_graph_excludes_nobody() {
    let handle = handle_with(ProcessCapabilities::TASK_EXECUTION, false).await;
    let [a, b, c] = [20, 30, 40].map(scheduling_peer);
    update_test_members(
        &handle,
        &[
            reporting(&a, &[b.id, c.id]),
            reporting(&b, &[a.id, c.id]),
            reporting(&c, &[a.id, b.id]),
        ],
    );
    assert_eq!(placement_schedulers(&handle), [a.id, b.id, c.id]);
    let reported = handle.local_projection_digest();
    update_test_members(&handle, &[a.clone(), b.clone(), c.clone()]);
    assert_eq!(handle.local_projection_digest(), reported);
    handle.shutdown().await;
}
