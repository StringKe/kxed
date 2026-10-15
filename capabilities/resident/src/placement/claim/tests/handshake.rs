//! 握手任务体的合同：脚本化前任 + 本地 fabric 分发，覆盖 Retained 重试、
//! 启动静默期、epoch 绑定与视图变化时的放弃。

use super::super::*;
use super::{fast_settings, node, room_key, room_round, settings, AskFuture, ScriptedRelease};
use crate::table::{ClaimAdmission, ResidentTable};
use crate::wire::ResidentReleaseOutcome;
use kxed_fabric::{Envelope, MailboxHandler};
use std::sync::atomic::AtomicUsize;

fn admitted_round(admission: ClaimAdmission) -> u64 {
    match admission {
        ClaimAdmission::Started(round) => round,
        _ => panic!("expected a fresh handshake round"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retained_replies_are_never_treated_as_cleared_and_the_gate_keeps_retrying() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(ScriptedRelease {
        calls: calls.clone(),
        script: vec![
            ResidentReleaseOutcome::Retained,
            ResidentReleaseOutcome::Retained,
            ResidentReleaseOutcome::Released,
        ],
        fence: 0,
    });
    let fabric = FabricHandle::local_only(handler).await;
    // placement 眼中的「本机」与 fabric 的真实身份刻意不同：`with_fixed_
    // foreign`（`placement/tests.rs`）已经证明这条解耦对测试是安全的。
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
    let deadline = Instant::now() + kxed_core::testing::UNTESTED_DEADLINE;

    let fence = FenceSource::new();
    let cleared = resolve_predecessor(
        &fabric,
        &placement,
        &fence,
        &room_round(1),
        predecessor,
        deadline,
        &settings(),
    )
    .await;

    assert!(cleared);
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
    let snapshot = placement.metrics().snapshot();
    assert_eq!(snapshot.claim_retained, 2);
    assert_eq!(snapshot.claim_released, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_handshake_clears_the_claim_set_once_every_predecessor_replies() {
    let handler = Arc::new(ScriptedRelease {
        calls: Arc::new(AtomicUsize::new(0)),
        script: vec![ResidentReleaseOutcome::Absent],
        fence: 0,
    });
    let fabric = FabricHandle::local_only(handler).await;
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
    let stamp = stamp_of(&placement);
    let table = Arc::new(ResidentTable::new(4, 4_096));
    let key = room_key();
    let now = Instant::now();
    let ttl = claim_span(&fast_settings());
    let round = admitted_round(table.claim_begin(&key, stamp, now, ttl));

    let started = Instant::now();
    let fence = Arc::new(FenceSource::new());
    run_handshake(
        fabric,
        placement.clone(),
        table.clone(),
        fence.clone(),
        room_round(round),
        fast_settings(),
    )
    .await;

    assert_eq!(placement.metrics().snapshot().claim_absent, 1);
    let quiet = claim_span(&fast_settings());
    assert!(
        started.elapsed() >= quiet,
        "启动静默期必须覆盖本进程从未见过的前任"
    );
    // 同代次放行且只放行一次；放行之后 slot 还没装好，并发调用只能等待。
    let now = Instant::now();
    assert!(matches!(
        table.claim_begin(&key, stamp, now, ttl),
        ClaimAdmission::Proceed
    ));
    assert!(matches!(
        table.claim_begin(&key, stamp, now, ttl),
        ClaimAdmission::Pending
    ));
    table.claim_finish(&key);
    // 陈旧代次的 Cleared 不放行，原地变成新一轮握手。
    let stale = ClaimStamp {
        epoch: stamp.epoch + 1,
        lease_generation: stamp.lease_generation,
    };
    admitted_round(table.claim_begin(&key, stale, now, ttl));
    assert!(matches!(
        table.claim_begin(&key, stale, now, ttl),
        ClaimAdmission::Pending
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_handshake_abandons_when_the_view_changes_before_it_completes() {
    let handler = Arc::new(ScriptedRelease {
        calls: Arc::new(AtomicUsize::new(0)),
        script: vec![ResidentReleaseOutcome::Absent],
        fence: 0,
    });
    let fabric = FabricHandle::local_only(handler).await;
    let local = node(1);
    let predecessor = fabric.local_id();
    let placement = Arc::new(PlacementState::clustered(local, Instant::now()));
    let view = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1)],
        false,
        Instant::now(),
        Instant::now(),
    );
    placement.publish(view);
    let stamp = stamp_of(&placement);
    let table = Arc::new(ResidentTable::new(4, 4_096));
    let key = room_key();
    let ttl = claim_span(&fast_settings());
    let round = admitted_round(table.claim_begin(&key, stamp, Instant::now(), ttl));
    let handshake = tokio::spawn(run_handshake(
        fabric,
        placement.clone(),
        table.clone(),
        Arc::new(FenceSource::new()),
        room_round(round),
        fast_settings(),
    ));
    // 握手在静默期内：此时视图多出一个成员。
    tokio::time::sleep(Duration::from_millis(50)).await;
    let changed = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1), (node(7), 1)],
        false,
        Instant::now(),
        Instant::now(),
    );
    placement.publish(changed);
    handshake.await.expect("handshake task");

    assert_eq!(placement.metrics().snapshot().claim_stale, 1);
    admitted_round(table.claim_begin(&key, stamp, Instant::now(), ttl));
}

#[tokio::test(start_paused = true)]
async fn unreachable_predecessor_is_not_cleared_one_millisecond_before_its_lease_expires() {
    struct NeverAsked;
    impl MailboxHandler for NeverAsked {
        fn on_tell(&self, _envelope: Envelope) {}
        fn on_ask(&self, _envelope: Envelope) -> AskFuture {
            Box::pin(async { panic!("unreachable predecessor must never actually answer") })
        }
    }
    let fabric = FabricHandle::local_only(Arc::new(NeverAsked)).await;
    // 从未连接过的 NodeId：`Dest::Node(predecessor)` 必然拿不到 session，
    // `ask` 会以 `AskError::NoRoute` 收场，模拟「联系不上」而不需要真实网络。
    let predecessor = node(999);
    let local = node(1);
    let departed_at = Instant::now();
    let placement = Arc::new(PlacementState::clustered(local, departed_at));
    let with_predecessor = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1)],
        false,
        departed_at,
        departed_at,
    );
    placement.publish(with_predecessor);
    tokio::time::advance(Duration::from_millis(1)).await;
    let after = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1)],
        false,
        Instant::now(),
        Instant::now(),
    );
    let recorded_departure = after.left_at(predecessor).expect("departure recorded");
    placement.publish(after);

    let settings = settings();
    let safe_at = recorded_departure + departed_hold(&settings);
    let claim = room_round(1);
    let handle = tokio::spawn({
        let placement = placement.clone();
        let deadline = safe_at + Duration::from_secs(10);
        async move {
            let fence = FenceSource::new();
            resolve_predecessor(
                &fabric,
                &placement,
                &fence,
                &claim,
                predecessor,
                deadline,
                &settings,
            )
            .await
        }
    });

    // 推进到刚好差 1 毫秒：门控绝不能提前放行。
    let almost = safe_at
        .saturating_duration_since(Instant::now())
        .saturating_sub(Duration::from_millis(1));
    tokio::time::advance(almost).await;
    tokio::task::yield_now().await;
    assert!(!handle.is_finished());

    // 跨过边界：立刻放行，且计入 lease_wait。
    tokio::time::advance(Duration::from_millis(2)).await;
    assert!(handle.await.expect("task did not panic"));
    assert_eq!(placement.metrics().snapshot().claim_lease_wait, 1);
}

/// 多数派判离有先后：本机在 degraded 视图里先看到前任离开时，它仍可能凭后判离者的探针续约，
/// `lease_wait` 只能从本机第一次在非 degraded 视图里确认离开的时刻起算。
#[tokio::test(start_paused = true)]
async fn lease_wait_starts_when_a_healthy_view_confirms_the_departure() {
    struct NeverAsked;
    impl MailboxHandler for NeverAsked {
        fn on_tell(&self, _envelope: Envelope) {}
        fn on_ask(&self, _envelope: Envelope) -> AskFuture {
            Box::pin(async { panic!("unreachable predecessor must never actually answer") })
        }
    }
    let fabric = FabricHandle::local_only(Arc::new(NeverAsked)).await;
    let predecessor = node(999);
    let local = node(1);
    let t0 = Instant::now();
    let placement = Arc::new(PlacementState::clustered(local, t0));
    let with_predecessor = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1)],
        false,
        t0,
        t0,
    );
    placement.publish(with_predecessor);
    tokio::time::advance(Duration::from_millis(1)).await;
    let now = Instant::now();
    let unconfirmed = PlacementView::build(local, &placement.view(), &[(local, 1)], true, now, now);
    assert_eq!(unconfirmed.left_at(predecessor), None);
    placement.publish(unconfirmed);

    let settings = settings();
    let hold = departed_hold(&settings);
    let claim = room_round(1);
    let handle = tokio::spawn({
        let placement = placement.clone();
        let deadline = t0 + Duration::from_secs(60);
        async move {
            let fence = FenceSource::new();
            resolve_predecessor(
                &fabric,
                &placement,
                &fence,
                &claim,
                predecessor,
                deadline,
                &settings,
            )
            .await
        }
    });

    tokio::time::advance(hold).await;
    tokio::task::yield_now().await;
    assert!(!handle.is_finished(), "degraded 期间的离开没有 quorum 背书");
    let confirmed_at = Instant::now();
    let healthy = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1)],
        false,
        confirmed_at,
        confirmed_at,
    );
    assert_eq!(healthy.left_at(predecessor), Some(confirmed_at));
    placement.publish(healthy);

    let almost = (confirmed_at + hold)
        .saturating_duration_since(Instant::now())
        .saturating_sub(Duration::from_millis(1));
    tokio::time::advance(almost).await;
    tokio::task::yield_now().await;
    assert!(!handle.is_finished());
    tokio::time::advance(Duration::from_millis(2)).await;
    assert!(handle.await.expect("task did not panic"));
    assert_eq!(placement.metrics().snapshot().claim_lease_wait, 1);
}
