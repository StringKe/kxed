use super::*;
use kxed_fabric::{EchoHandler, FabricConfig, NodeCapabilities};
use std::sync::Arc;

fn config(seeds: Vec<String>) -> FabricConfig {
    let mut config = FabricConfig::with_ephemeral_ports().expect("ephemeral config");
    config.capabilities = NodeCapabilities::ALL;
    config.seeds = seeds;
    config.placement_quorum = 2;
    config
}

async fn wait_until(mut predicate: impl FnMut() -> bool, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !predicate() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what} did not happen in time"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ownership_is_unavailable_below_quorum_and_unique_once_the_cluster_agrees() {
    let first = FabricHandle::boot(config(Vec::new()), Arc::new(EchoHandler))
        .await
        .expect("boot first");
    let first_placement = FabricCronPlacement::new(first.clone());
    let schedule = [7u8; 16];
    assert_eq!(
        first_placement.ownership(&schedule),
        CronOwnership::Unavailable,
        "孤立进程不得触发任何 cron"
    );

    let seeds = vec![first.gossip_advertise().unwrap().to_string()];
    let second = FabricHandle::boot(config(seeds), Arc::new(EchoHandler))
        .await
        .expect("boot second");
    let second_placement = FabricCronPlacement::new(second.clone());
    wait_until(
        || first.placement_agreement().holds() && second.placement_agreement().holds(),
        "two processes agreeing on one placement view",
    )
    .await;
    let verdicts = [
        first_placement.ownership(&schedule),
        second_placement.ownership(&schedule),
    ];
    assert!(verdicts.contains(&CronOwnership::Owned), "{verdicts:?}");
    assert!(verdicts.contains(&CronOwnership::Foreign), "{verdicts:?}");
    for other in [[1u8; 16], [2u8; 16], [3u8; 16]] {
        let a = first_placement.ownership(&other);
        let b = second_placement.ownership(&other);
        assert_ne!(
            a, b,
            "同一 schedule 在两个进程上不得同时 Owned 或同时 Foreign"
        );
    }

    second.shutdown().await;
    wait_until(
        || first_placement.ownership(&schedule) == CronOwnership::Unavailable,
        "survivor falling back to Unavailable once it is alone",
    )
    .await;
    let reply = first_placement
        .send_seen_handoff(
            &schedule,
            Bytes::from_static(b"x"),
            Duration::from_millis(200),
        )
        .await;
    assert_eq!(reply, Err(CronHandoffError::Unreachable));
    first.shutdown().await;
}

/// 收敛到 `unreachable == 0` 需要多久取决于 mesh session 什么时候建立，不取决于
/// 重试了多少次：用 deadline 收口，不用次数。
async fn settled_round(round: impl Fn() -> CronRoundFuture, kind: &str) -> CronRound {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let attempt = round().await;
        if attempt.unreachable == 0 {
            return attempt;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{kind} round never reached the peer"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// `unreachable > 0` 是发起方判定「这一轮没 settle」的唯一依据：任何一次
/// 投递失败都不能被悄悄丢掉当成空轮次。probe 与 cancel 共用同一条扇出，
/// 两条都要证明能真的打到对端，否则 resume fence 会把失联当成确认。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_and_probe_rounds_collect_every_peer_reply_and_count_the_unreachable() {
    let first = FabricHandle::boot(config(Vec::new()), Arc::new(EchoHandler))
        .await
        .expect("boot first");
    let seeds = vec![first.gossip_advertise().unwrap().to_string()];
    let second = FabricHandle::boot(config(seeds), Arc::new(EchoHandler))
        .await
        .expect("boot second");
    let placement = FabricCronPlacement::new(first.clone());
    let peer = second.local_id();
    wait_until(
        || first.with_eligible_task_schedulers(|nodes| nodes.contains(&peer)),
        "the peer joining the scheduling projection",
    )
    .await;

    let starved = placement
        .cancel_schedule(Bytes::from_static(b"cancel"), Duration::ZERO)
        .await;
    assert_eq!(starved.unreachable, 1, "投递失败必须计入 unreachable");

    let starved = placement
        .probe_schedule(Bytes::from_static(b"probe"), Duration::ZERO)
        .await;
    assert_eq!(starved.unreachable, 1, "probe 的失败同样计入 unreachable");

    // mesh session 的建立晚于 gossip 成员视图：这正是取消要靠重试收敛的
    // 原因，重跑整轮是幂等的。
    let cancelled = settled_round(
        || placement.cancel_schedule(Bytes::from_static(b"cancel"), Duration::from_secs(2)),
        "cancel",
    )
    .await;
    assert_eq!(cancelled.replies.len(), 1, "取消必须收齐对端应答");
    let probed = settled_round(
        || placement.probe_schedule(Bytes::from_static(b"probe"), Duration::from_secs(2)),
        "probe",
    )
    .await;
    assert_eq!(probed.replies.len(), 1, "probe 必须收齐对端应答");

    second.shutdown().await;
    wait_until(
        || first.with_eligible_task_schedulers(|nodes| !nodes.contains(&peer)),
        "the peer leaving the scheduling projection",
    )
    .await;
    for alone in [
        placement
            .cancel_schedule(Bytes::from_static(b"cancel"), Duration::from_millis(200))
            .await,
        placement
            .probe_schedule(Bytes::from_static(b"probe"), Duration::from_millis(200))
            .await,
    ] {
        assert!(alone.replies.is_empty());
        assert_eq!(alone.unreachable, 0, "没有对端等于本机就是最终权威");
    }
    first.shutdown().await;
}
