//! `left_at` 环形缓冲溢出后的门控测试：免握手、新握手的 `Cleared` 与先前的 `Cleared` 缓存均须等待被挤出前任的持有期结束，且降级视图下的溢出不提前计时。

use super::super::*;
use super::{node, room_key, room_round, skip_settings, ScriptedRelease};
use crate::resident::table::{ClaimAdmission, ResidentTable};
use crate::resident::wire::ResidentReleaseOutcome;
use std::sync::atomic::AtomicUsize;

/// 环只有 64 槽：同一时刻的第 65 个离开事件必然挤掉一条仍在窗口内的记录。
const OVERFLOWING: u128 = 65;

/// 从 `start` 出发让 `count` 个互不相同的节点依次加入再离开，全部发生在 `at`。
fn churn(
    start: &PlacementView,
    local: NodeId,
    count: u128,
    degraded: bool,
    at: Instant,
) -> PlacementView {
    let mut view = None::<PlacementView>;
    for index in 0..count {
        let peer = node(100 + index);
        let previous = view.as_ref().unwrap_or(start);
        let joined =
            PlacementView::build(local, previous, &[(local, 1), (peer, 1)], degraded, at, at);
        view = Some(PlacementView::build(
            local,
            &joined,
            &[(local, 1)],
            degraded,
            at,
            at,
        ));
    }
    view.expect("count > 0")
}

fn started_round(admission: ClaimAdmission) -> u64 {
    match admission {
        ClaimAdmission::Started(round) => round,
        _ => panic!("expected a fresh handshake round"),
    }
}

/// 握手目标集为空也不能立刻放行。窗口放宽到 `claim_span > departed_hold`，环里留下的记录先出窗口，剩下的等待只可能来自溢出锚点。
#[tokio::test(start_paused = true)]
async fn a_handshake_does_not_clear_before_the_overflow_span_has_passed() {
    let settings = ResidentSettings {
        placement_lease_duration: Duration::from_millis(200),
        placement_claim_grace: Duration::from_secs(10),
        ..ResidentSettings::default()
    };
    let span = claim_span(&settings);
    let hold = departed_hold(&settings);
    assert!(span > hold);
    let handler = Arc::new(ScriptedRelease {
        calls: Arc::new(AtomicUsize::new(0)),
        script: vec![ResidentReleaseOutcome::Absent],
        fence: 0,
    });
    let calls = handler.calls.clone();
    let fabric = FabricHandle::local_only(handler).await;
    let local = node(1);
    let placement = Arc::new(PlacementState::clustered(local, Instant::now()));
    // 启动静默期早已走完：之后的等待与 `ready_at()` 无关。
    tokio::time::advance(span * 2).await;
    let overflowed_at = Instant::now();
    let view = churn(&placement.view(), local, OVERFLOWING, false, overflowed_at);
    assert_eq!(view.left_at_evicted(), 1);
    placement.publish(view);
    tokio::time::advance(hold + Duration::from_millis(1)).await;

    let stamp = stamp_of(&placement);
    let table = Arc::new(ResidentTable::new(4, 4_096));
    let key = room_key();
    let round = started_round(table.claim_begin(&key, stamp, Instant::now(), span));
    run_handshake(
        fabric,
        placement.clone(),
        table.clone(),
        Arc::new(FenceSource::new()),
        room_round(round),
        settings,
    )
    .await;

    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(Instant::now(), overflowed_at + span);
    assert!(matches!(
        table.claim_begin(&key, stamp, Instant::now(), span),
        ClaimAdmission::Proceed
    ));
}

/// 溢出前缓存的 `Cleared` 未探测过被挤出的前任；溢出推进 epoch 后先前的缓存结论立即失效。
#[test]
fn a_cleared_conclusion_cached_before_the_overflow_is_not_reused() {
    let local = node(1);
    let t0 = Instant::now();
    let placement = PlacementState::clustered(local, t0);
    let settings = skip_settings();
    let span = claim_span(&settings);
    let table = ResidentTable::new(4, 4_096);
    let key = room_key();
    let before = stamp_of(&placement);
    let round = started_round(table.claim_begin(&key, before, t0, span));
    table.claim_mark_cleared(&key, round, before, t0 + span * 10);

    placement.publish(churn(&placement.view(), local, OVERFLOWING, false, t0));
    let after = stamp_of(&placement);
    assert_ne!(after, before);
    started_round(table.claim_begin(&key, after, t0, span));
}

/// 降级视图无法确认被挤出的前任已离开候选集，任意时长下均不跳过握手且 `wait_quiet` 直接返回 `false`，待恢复健康后才起算 `claim_span`。
#[tokio::test(start_paused = true)]
async fn an_overflow_inside_a_degraded_view_only_starts_counting_once_healthy() {
    let local = node(1);
    let t0 = Instant::now();
    let placement = PlacementState::clustered(local, t0);
    let settings = skip_settings();
    let span = claim_span(&settings);
    let degraded = churn(&placement.view(), local, OVERFLOWING, true, t0);
    assert_eq!(degraded.left_at_evicted(), 1);
    placement.publish(degraded);

    assert!(!can_skip_probe(&placement, &settings, t0 + span * 100));
    assert_eq!(quiet_until(&placement, span), None);
    assert!(!wait_quiet(&placement, stamp_of(&placement), span).await);

    let recovered = t0 + span * 3;
    let healthy = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1)],
        false,
        recovered,
        recovered,
    );
    placement.publish(healthy);
    assert_eq!(quiet_until(&placement, span), Some(recovered + span));
    assert!(!can_skip_probe(
        &placement,
        &settings,
        recovered + span - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&placement, &settings, recovered + span));
    assert_eq!(placement.metrics().snapshot().claim_skipped, 1);
}

/// 健康视图里的溢出从发生那一刻起算；后来再进出 degraded 不清掉也不推迟这个锚点（与已确认的离开记录同一条规则）。
#[test]
fn a_healthy_overflow_keeps_its_anchor_across_a_later_degraded_episode() {
    let local = node(1);
    let t0 = Instant::now();
    let placement = PlacementState::clustered(local, t0);
    let span = claim_span(&skip_settings());
    let overflowed_at = t0 + span * 2;
    placement.publish(churn(
        &placement.view(),
        local,
        OVERFLOWING,
        false,
        overflowed_at,
    ));
    assert_eq!(quiet_until(&placement, span), Some(overflowed_at + span));

    for (degraded, at) in [(true, span * 3), (false, span * 4)] {
        let at = t0 + at;
        let next = PlacementView::build(local, &placement.view(), &[(local, 1)], degraded, at, at);
        placement.publish(next);
        assert_eq!(quiet_until(&placement, span), Some(overflowed_at + span));
    }
}

/// 已起算的健康锚点证明不了后来在 degraded 里被挤掉的前任：再次溢出时锚点作废，恢复健康后重新起算。
#[test]
fn a_degraded_overflow_voids_an_earlier_healthy_anchor() {
    let local = node(1);
    let t0 = Instant::now();
    let placement = PlacementState::clustered(local, t0);
    let span = claim_span(&skip_settings());
    placement.publish(churn(&placement.view(), local, OVERFLOWING, false, t0));
    assert_eq!(quiet_until(&placement, span), Some(t0 + span));

    let again = t0 + span * 2;
    placement.publish(churn(&placement.view(), local, OVERFLOWING, true, again));
    assert_eq!(quiet_until(&placement, span), None);

    let recovered = t0 + span * 5;
    let healthy = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1)],
        false,
        recovered,
        recovered,
    );
    placement.publish(healthy);
    assert_eq!(quiet_until(&placement, span), Some(recovered + span));
}
