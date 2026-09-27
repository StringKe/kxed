//! fence 的跨节点合同：接管方必须吸收前任回报的 fence 高水位，且租约在静默期
//! 里失效过一次时整轮握手作废——那段缺席时间里别的进程完全可能已经接管。

use super::super::*;
use super::{fast_settings, node, room_key, ScriptedRelease};
use crate::table::{ClaimAdmission, ResidentTable};
use crate::wire::ResidentReleaseOutcome;
use std::sync::atomic::AtomicUsize;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_predecessor_with_a_larger_fence_raises_the_local_fence_source() {
    let fence = Arc::new(FenceSource::new());
    let issued = fence.next();
    let predecessor_fence = issued + (1 << 31);
    let handler = Arc::new(ScriptedRelease {
        calls: Arc::new(AtomicUsize::new(0)),
        script: vec![ResidentReleaseOutcome::Released],
        fence: predecessor_fence,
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
    let table = Arc::new(ResidentTable::new(4, 4_096));
    let key = room_key();
    assert!(fence.next() < predecessor_fence);
    let stamp = stamp_of(&placement);
    let ttl = claim_span(&fast_settings());
    let round = match table.claim_begin(&key, stamp, Instant::now(), ttl) {
        ClaimAdmission::Started(round) => round,
        _ => panic!("expected a fresh handshake round"),
    };

    run_handshake(
        fabric,
        placement.clone(),
        table.clone(),
        fence.clone(),
        key.clone(),
        fast_settings(),
        round,
    )
    .await;

    // 前任的 fence 可以比本机刚发放的还大（它启动更早，或在同一秒里发放过很
    // 多次）；接管方必须吸收它的高水位，否则新 owner 的写入会被业务的乐观锁
    // 永久拒绝。
    assert!(fence.next() > predecessor_fence);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_predecessor_fence_far_ahead_of_the_clock_is_rejected_and_not_cleared() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(ScriptedRelease {
        calls: calls.clone(),
        script: vec![ResidentReleaseOutcome::Released],
        fence: u64::MAX,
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
    let fence = FenceSource::new();
    let issued = fence.next();

    let cleared = resolve_predecessor(
        &fabric,
        &placement,
        &fence,
        &room_key(),
        predecessor,
        Instant::now() + Duration::from_secs(5),
        &fast_settings(),
    )
    .await;

    assert!(!cleared, "吸收不了前任高水位时不能判前任已清除");
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(placement.metrics().snapshot().claim_released, 0);
    let first = fence.next();
    assert!(first > issued && first < u64::MAX);
    assert!(fence.next() > first, "fence 必须继续严格递增");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lease_lapse_during_the_quiet_period_abandons_the_handshake() {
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
    placement.refresh_lease(Instant::now(), Duration::from_millis(10));
    let stamp = stamp_of(&placement);
    let table = Arc::new(ResidentTable::new(4, 4_096));
    let key = room_key();
    let ttl = claim_span(&fast_settings());
    let round = match table.claim_begin(&key, stamp, Instant::now(), ttl) {
        ClaimAdmission::Started(round) => round,
        _ => panic!("expected a fresh handshake round"),
    };
    let handshake = tokio::spawn(run_handshake(
        fabric,
        placement.clone(),
        table.clone(),
        Arc::new(FenceSource::new()),
        key.clone(),
        fast_settings(),
        round,
    ));

    // 冻结恢复：视图指纹与 epoch 都没变，只有租约代次前进了——而缺席的这段
    // 时间里别的进程完全可能已经接管本机的实体。
    tokio::time::sleep(Duration::from_millis(50)).await;
    let resumed = Instant::now();
    assert!(placement.lease_lapsed(resumed));
    placement.refresh_lease(resumed, Duration::from_secs(30));
    handshake.await.expect("handshake task");

    assert_eq!(placement.metrics().snapshot().claim_stale, 1);
    assert!(matches!(
        table.claim_begin(&key, stamp_of(&placement), Instant::now(), ttl),
        ClaimAdmission::Started(_)
    ));
}
