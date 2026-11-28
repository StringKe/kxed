//! 接管握手的并发扇出上限与传输层失败分类测试，防止再平衡期间大量冷 key 同时发起询问耗尽对端流控信用。

use super::super::ask::{ask_failure, ReleaseAskOutcome};
use super::super::*;
use super::{digest, node, room_key, room_round, settings, AskFuture};
use crate::fabric::{AskError, AskHandlerError, Envelope, MailboxHandler};
use crate::resident::table::{ClaimAdmission, ResidentTable};
use std::sync::atomic::{AtomicUsize, Ordering};

/// 验证 `resolve_all` 的同时在途峰值严格不超过配置的并发上限。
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
    let limit = crate::resident::settings::MAX_RESIDENT_CLAIM_CONCURRENCY;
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

/// `AskError` 三类结局互斥且完备：背压走退避重试，未送达走不可达重试，可能已执行一律判为未清除。
#[test]
fn transport_failures_map_to_exactly_one_handshake_conclusion() {
    for error in [AskError::Busy, AskError::Overloaded] {
        assert!(matches!(
            ask_failure(&error),
            ReleaseAskOutcome::Backpressure
        ));
    }
    for error in [AskError::PeerDead, AskError::Closed, AskError::NoRoute] {
        assert!(matches!(
            ask_failure(&error),
            ReleaseAskOutcome::Unreachable
        ));
    }
    for error in [
        AskError::Timeout,
        AskError::Interrupted,
        AskError::TooLarge,
        AskError::Handler(bytes::Bytes::from_static(b"boom")),
    ] {
        assert!(matches!(ask_failure(&error), ReleaseAskOutcome::Uncertain));
    }
}

#[test]
fn handshake_backoff_doubles_with_half_jitter_up_to_one_second() {
    for settings in [settings(), ResidentSettings::default()] {
        assert_eq!(backoff_ceiling(&settings), Duration::from_secs(1));
        assert!(backoff_ceiling(&settings) * 4 <= claim_span(&settings));
    }
    let ceiling = backoff_ceiling(&settings());
    for entropy in [0, 7, u64::MAX] {
        for attempt in 0..12 {
            let base = RETRY_BACKOFF.saturating_mul(1 << attempt).min(ceiling);
            let waited = handshake_backoff(entropy, attempt, ceiling);
            assert!(waited >= base / 2, "{attempt}: {waited:?}");
            assert!(waited <= base, "{attempt}: {waited:?}");
        }
    }
}

/// 同一批指向相同前任的冷 key 被 `Retained` 或 `Busy` 拒绝后退避时长各异，且同一 key 跨轮次不重复节奏。
#[test]
fn keys_waiting_on_one_predecessor_do_not_retry_in_lockstep() {
    let predecessor = node(7);
    let ceiling = backoff_ceiling(&settings());
    let claims: Vec<ClaimRound> = (0..32u64)
        .map(|round| ClaimRound {
            key: room_key(),
            digest: digest(&format!("room-{round}")),
            round: round + 1,
        })
        .collect();
    for attempt in 0..3 {
        let waits: std::collections::HashSet<Duration> = claims
            .iter()
            .map(|claim| handshake_backoff(backoff_entropy(claim, predecessor), attempt, ceiling))
            .collect();
        assert_eq!(waits.len(), claims.len(), "attempt {attempt}");
    }
    let rounds: std::collections::HashSet<Duration> = (1..=32)
        .map(|round| {
            let entropy = backoff_entropy(&room_round(round), predecessor);
            handshake_backoff(entropy, 0, ceiling)
        })
        .collect();
    assert_eq!(rounds.len(), 32);
}

/// 前任返回处理器级错误时可能已执行释放，门控直接判为未清除且绝不重发。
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
        &room_round(1),
        predecessor,
        Instant::now() + Duration::from_secs(5),
        &settings(),
    )
    .await;

    assert!(!cleared);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// 前任始终留在视图内且无应答时，门控持续重试直至握手截止时刻到期并清理 `InFlight` 占位。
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
    // 未连接的 NodeId 仍在视图内（无 `left_at` 记录），`ask` 返回 `NoRoute` 且不会走租约等待路径。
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
        room_round(round),
        settings(),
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
