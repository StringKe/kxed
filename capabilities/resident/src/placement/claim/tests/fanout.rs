//! 接管握手的扇出上限与传输层失败分类：再平衡时同时冷激活的 key 很多，每个
//! key 又向全部前任发 ask，无上限并发会直接打爆对端的 peer credit。

use super::super::ask::{ask_failure, ReleaseAskOutcome};
use super::super::*;
use super::{node, room_key, settings, AskFuture};
use crate::table::{ClaimAdmission, ResidentTable};
use kxed_fabric::{AskErr, AskHandlerError, Envelope, MailboxHandler};
use std::sync::atomic::{AtomicUsize, Ordering};

/// `resolve_all` 是 `run_handshake` 真正使用的那一个扇出组合子；这里用一个记录
/// 「同时在途峰值」的解析器驱动它，峰值绝不允许超过配置上限。
#[tokio::test(start_paused = true)]
async fn predecessor_resolution_never_exceeds_the_configured_concurrency() {
    let inflight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let targets: Vec<NodeId> = (1..=20).map(node).collect();

    let cleared = resolve_all(targets, 4, |_predecessor| {
        let inflight = inflight.clone();
        let peak = peak.clone();
        async move {
            let now = inflight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
            inflight.fetch_sub(1, Ordering::SeqCst);
            true
        }
    })
    .await;

    assert!(cleared);
    assert_eq!(peak.load(Ordering::SeqCst), 4);
    assert_eq!(inflight.load(Ordering::SeqCst), 0);
}

/// 取配置上限 64 时恰好 64 个前任同时在途，其余排队等空位而不是报错，全部解析完成。
#[tokio::test(start_paused = true)]
async fn the_maximum_claim_concurrency_runs_exactly_that_many_and_queues_the_rest() {
    let limit = crate::settings::MAX_RESIDENT_CLAIM_CONCURRENCY;
    let inflight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let resolved = Arc::new(AtomicUsize::new(0));
    let targets: Vec<NodeId> = (1..=limit as u128 + 36).map(node).collect();

    let cleared = resolve_all(targets, limit, |_predecessor| {
        let (inflight, peak, resolved) = (inflight.clone(), peak.clone(), resolved.clone());
        async move {
            let now = inflight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
            inflight.fetch_sub(1, Ordering::SeqCst);
            resolved.fetch_add(1, Ordering::SeqCst);
            true
        }
    })
    .await;

    assert!(cleared);
    assert_eq!(peak.load(Ordering::SeqCst), limit);
    assert_eq!(resolved.load(Ordering::SeqCst), limit + 36);
    assert_eq!(inflight.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn one_unresolved_predecessor_fails_the_whole_fanout() {
    let targets: Vec<NodeId> = (1..=8).map(node).collect();
    let cleared = resolve_all(
        targets,
        2,
        |predecessor| async move { predecessor != node(5) },
    )
    .await;
    assert!(!cleared);
}

/// `AskErr` 的三类结局互斥且完备，映射必须逐项对上：背压退避重试，确定没送达
/// 的重试，可能已执行的一律当作未清除。
#[test]
fn transport_failures_map_to_exactly_one_handshake_conclusion() {
    for error in [AskErr::Busy, AskErr::Overloaded] {
        assert!(matches!(
            ask_failure(&error),
            ReleaseAskOutcome::Backpressure
        ));
    }
    for error in [AskErr::PeerDead, AskErr::Closed, AskErr::NoRoute] {
        assert!(matches!(
            ask_failure(&error),
            ReleaseAskOutcome::Unreachable
        ));
    }
    for error in [
        AskErr::Timeout,
        AskErr::Interrupted,
        AskErr::TooLarge,
        AskErr::Handler(bytes::Bytes::from_static(b"boom")),
    ] {
        assert!(matches!(ask_failure(&error), ReleaseAskOutcome::Uncertain));
    }
}

#[tokio::test(start_paused = true)]
async fn backpressure_backoff_grows_but_stays_bounded_and_jittered() {
    let mut previous = Duration::ZERO;
    for attempt in 0..8 {
        let waited = backpressure_backoff(node(7), attempt);
        assert!(waited >= RETRY_BACKOFF / 2, "{attempt}: {waited:?}");
        assert!(waited <= RETRY_BACKOFF * 32, "{attempt}: {waited:?}");
        if attempt < 5 {
            assert!(waited >= previous / 2, "{attempt}: {waited:?}");
        }
        previous = waited;
    }
}

/// 前任回了一个 handler 级错误：它可能已经执行过这次释放，也可能没有。重试换
/// 不来更强的结论，只能当作未清除，且绝不重发。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_predecessor_that_may_have_executed_is_never_asked_twice() {
    struct Failing {
        calls: Arc<AtomicUsize>,
    }
    impl MailboxHandler for Failing {
        fn on_tell(&self, _envelope: Envelope) {}
        fn on_ask(&self, _envelope: Envelope) -> AskFuture {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(AskHandlerError::Handler(bytes::Bytes::from_static(b"boom"))) })
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let fabric = FabricHandle::local_only(Arc::new(Failing {
        calls: calls.clone(),
    }))
    .await;
    let local = node(1);
    let predecessor = fabric.local_id();
    let placement = Arc::new(PlacementState::clustered(local, Instant::now()));
    let now = Instant::now();
    let view = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1)],
        false,
        now,
        now,
    );
    placement.publish(view);

    let fence = FenceSource::new();
    let cleared = resolve_predecessor(
        &fabric,
        &placement,
        &fence,
        &room_key(),
        predecessor,
        Instant::now() + Duration::from_secs(5),
        &settings(),
    )
    .await;

    assert!(!cleared);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// 前任始终在视图里且永不作答：门控只能反复重试同一个 ask，直到本次握手的
/// deadline 到期才放弃，并撤掉自己留下的 `InFlight` 占位。
#[tokio::test(start_paused = true)]
async fn a_handshake_that_never_clears_abandons_the_claim_at_its_deadline() {
    struct NeverAsked;
    impl MailboxHandler for NeverAsked {
        fn on_tell(&self, _envelope: Envelope) {}
        fn on_ask(&self, _envelope: Envelope) -> AskFuture {
            Box::pin(async { panic!("an unroutable predecessor must never answer") })
        }
    }

    let fabric = FabricHandle::local_only(Arc::new(NeverAsked)).await;
    // 从未连接过的 NodeId：`ask` 必然以 `AskErr::NoRoute` 收场，且它仍在视图
    // 里（没有 `left_at`），因此不能退化成「等它的租约过期」。
    let predecessor = node(999);
    let local = node(1);
    let placement = Arc::new(PlacementState::clustered(local, Instant::now()));
    let now = Instant::now();
    let view = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1)],
        false,
        now,
        now,
    );
    placement.publish(view);
    let stamp = stamp_of(&placement);
    let table = Arc::new(ResidentTable::new(4, 4_096));
    let key = room_key();
    let ttl = claim_span(&settings());
    let round = match table.claim_begin(&key, stamp, Instant::now(), ttl) {
        ClaimAdmission::Started(round) => round,
        _ => panic!("expected a fresh handshake round"),
    };

    run_handshake(
        fabric,
        placement.clone(),
        table.clone(),
        Arc::new(FenceSource::new()),
        key.clone(),
        settings(),
        round,
    )
    .await;

    assert_eq!(placement.metrics().snapshot().claim_timeout, 1);
    assert_eq!(placement.metrics().snapshot().claim_lease_wait, 0);
    // 占位已撤销：下一次冷激活重新发起一轮完整握手。
    assert!(matches!(
        table.claim_begin(&key, stamp, Instant::now(), ttl),
        ClaimAdmission::Started(_)
    ));
}
