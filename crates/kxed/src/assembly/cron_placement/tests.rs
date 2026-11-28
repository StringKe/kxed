use super::*;
use kxed_runtime::fabric::{EchoHandler, FabricSettings, ProcessCapabilities};
use std::sync::Arc;

fn config(seeds: Vec<String>) -> FabricSettings {
    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.capabilities = ProcessCapabilities::ALL;
    config.seeds = seeds;
    config.placement_quorum = 2;
    config
}

async fn wait_until(mut predicate: impl FnMut() -> bool, what: &str) {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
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

/// 收敛到 `unreachable == 0` 需要多久取决于 mesh session 什么时候建立，不取决于重试了多少次：用 deadline 收口，不用次数。
async fn settled_round(round: impl Fn() -> CronRoundFuture, kind: &str) -> CronRound {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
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

/// `unreachable > 0` 是发起方判定「这一轮没 settle」的唯一依据：任何一次投递失败都不能被悄悄丢掉当成空轮次。
/// probe 与 cancel 共用同一条扇出，两条都要证明能真的打到对端，否则 resume fence 会把失联当成确认。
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

    // mesh session 的建立晚于 gossip 成员视图：这正是取消要靠重试收敛的原因，重跑整轮是幂等的。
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

/// 停摆成员多于并发上限时，排在后一波的成员只拿剩余预算：整轮在一个 deadline 内结束，到期未发出的计入 unreachable。
#[tokio::test(start_paused = true)]
async fn a_round_shares_one_deadline_across_fanout_waves() {
    let stalled = ROUND_FANOUT as u128 + 1;
    let targets: Vec<NodeId> = (0..=stalled).map(NodeId).collect();
    let deadline = Duration::from_secs(1);
    let asked = std::sync::Mutex::new(Vec::new());
    let round = fan_out(targets, deadline, |target, remaining| {
        asked.lock().unwrap().push(target);
        async move {
            if target == NodeId(0) {
                return Ok(Bytes::from_static(b"reply"));
            }
            tokio::time::sleep(remaining).await;
            Err(AskError::Timeout)
        }
    })
    .await;

    assert_eq!(round.replies, vec![Bytes::from_static(b"reply")]);
    assert_eq!(round.unreachable, ROUND_FANOUT + 1);
    let asked = asked.into_inner().unwrap();
    assert_eq!(asked.len(), ROUND_FANOUT + 1);
    assert!(
        !asked.contains(&NodeId(stalled)),
        "the second wave waited a full deadline of its own"
    );
}

/// 已建 session 却从不应答的成员（SIGSTOP 未判死）：ask 只能等满 deadline。记下每次 ask 到达的时刻。
struct Stalled(Arc<std::sync::Mutex<Vec<std::time::Instant>>>);

impl kxed_runtime::fabric::MailboxHandler for Stalled {
    fn on_tell(&self, _envelope: kxed_runtime::fabric::Envelope) {}

    fn on_ask(
        &self,
        _envelope: kxed_runtime::fabric::Envelope,
    ) -> crate::__private::DispatchFuture {
        self.0.lock().unwrap().push(std::time::Instant::now());
        Box::pin(std::future::pending())
    }
}

/// 串行宣告会把 schedule_cron 拖成停摆成员数乘以 deadline；与 cancel、probe 同一条有界并发扇出时，停摆成员的等待互相重叠，送达成员的应答照常收齐。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn announce_overlaps_stalled_members_and_still_collects_live_replies() {
    let first = FabricHandle::boot(config(Vec::new()), Arc::new(EchoHandler))
        .await
        .expect("boot first");
    let seeds = vec![first.gossip_advertise().unwrap().to_string()];
    let arrivals = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut peers = Vec::new();
    for handler in [
        Arc::new(Stalled(arrivals.clone())) as Arc<dyn kxed_runtime::fabric::MailboxHandler>,
        Arc::new(Stalled(arrivals.clone())),
        Arc::new(EchoHandler),
    ] {
        peers.push(
            FabricHandle::boot(config(seeds.clone()), handler)
                .await
                .expect("boot peer"),
        );
    }
    let placement = FabricCronPlacement::new(first.clone());
    let ids: Vec<_> = peers.iter().map(FabricHandle::local_id).collect();
    wait_until(
        || {
            first.session_count() == ids.len()
                && first
                    .with_eligible_task_schedulers(|nodes| ids.iter().all(|id| nodes.contains(id)))
        },
        "three peers joining the mesh and the scheduling projection",
    )
    .await;
    let warm = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while placement
        .announce_schedule(Bytes::from_static(b"warm"), Duration::from_millis(200))
        .await
        .is_empty()
    {
        assert!(
            tokio::time::Instant::now() < warm,
            "the live peer never answered"
        );
    }

    let deadline = Duration::from_secs(1);
    arrivals.lock().unwrap().clear();
    let replies = placement
        .announce_schedule(Bytes::from_static(b"announce"), deadline)
        .await;
    let arrivals = std::mem::take(&mut *arrivals.lock().unwrap());
    for peer in peers {
        peer.shutdown().await;
    }
    first.shutdown().await;

    assert_eq!(replies, vec![Bytes::from_static(b"announce")]);
    // 串行宣告要等前一个停摆成员的 deadline 到期才发下一个 ask；两个 ask 都在一个 deadline 内到达才说明等待互相重叠。
    // warm 轮的 ask 可能在清空之后才到，取最后两次到达，它们属于这一轮宣告。
    assert!(
        arrivals.len() >= 2,
        "both stalled members receive the announce"
    );
    let last = &arrivals[arrivals.len() - 2..];
    let spread = last[1].saturating_duration_since(last[0]);
    assert!(
        spread < deadline,
        "the second stalled member was asked only after the first one's deadline: {spread:?}"
    );
}
