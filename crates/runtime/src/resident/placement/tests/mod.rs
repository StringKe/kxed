mod commit;
mod departures;
mod epoch;
mod lease;

use super::*;
use crate::fabric::placement::{hrw_winner, key_digest};

fn node(id: u128) -> NodeId {
    NodeId(id)
}

fn digest(id: &str) -> [u8; 16] {
    key_digest("kxed.resident.tests.placement", id)
}

impl PlacementState {
    /// 测试专用：构造跳过 watch 循环、恒定返回 `Foreign(target)` 的放置状态，确定性驱动远端路由与重定向测试。
    pub(crate) fn fixed_foreign(local: NodeId, target: NodeId) -> Self {
        let now = Instant::now();
        let bootstrap = PlacementView::bootstrap(local, now);
        let view = PlacementView::build(local, &bootstrap, &[(target, 1)], false, now, now);
        let lease = PlacementLease::new(now);
        lease.refresh(now, Duration::from_secs(3600));
        Self {
            clustering_enabled: true,
            single_process: AtomicBool::new(false),
            lease,
            view_epoch: AtomicU64::new(view.epoch()),
            view: parking_lot::RwLock::new(Arc::new(view)),
            metrics: Arc::new(PlacementMetrics::default()),
            ready_at: now,
            primed: AtomicBool::new(true),
            lease_teardown: AtomicBool::new(false),
            quiet_since: parking_lot::Mutex::new(now),
            lease_generation: AtomicU64::new(0),
            primed_notify: tokio::sync::Notify::new(),
            epoch_tx: epoch_channel(),
            hosted: AtomicBool::new(false),
        }
    }

    /// 测试专用：相对当前视图发布单成员健康视图并立即续期租约，确保连续调用正常推进 epoch。
    pub(crate) fn publish_single(&self, local: NodeId, candidate: NodeId) {
        let now = Instant::now();
        let view = PlacementView::build(local, &self.view(), &[(candidate, 1)], false, now, now);
        self.publish(view);
        self.refresh_lease(now, Duration::from_secs(3600));
    }

    /// 测试专用：立即令租约过期而不变更视图或代次，用于在白盒测试中模拟进程长时间冻结后的失期 owner。
    pub(crate) fn expire_lease(&self) {
        self.lease.expire();
    }
}

#[test]
fn build_is_deterministic_and_order_independent() {
    let previous = PlacementView::bootstrap(node(1), Instant::now());
    let now = Instant::now();
    let ascending = [(node(1), 1), (node(2), 1), (node(3), 1)];
    let shuffled = [(node(3), 1), (node(1), 1), (node(2), 1)];
    let a = PlacementView::build(node(1), &previous, &ascending, false, now, now);
    let b = PlacementView::build(node(1), &previous, &shuffled, false, now, now);
    assert_eq!(a.digest(), b.digest());
    let key = digest("room-1");
    assert_eq!(hrw_winner(key, a.nodes()), hrw_winner(key, b.nodes()));
}

#[test]
fn generation_change_bumps_digest_but_not_hrw_owner() {
    let previous = PlacementView::bootstrap(node(1), Instant::now());
    let now = Instant::now();
    let before = PlacementView::build(
        node(1),
        &previous,
        &[(node(1), 1), (node(2), 1)],
        false,
        now,
        now,
    );
    let after = PlacementView::build(
        node(1),
        &before,
        &[(node(1), 2), (node(2), 1)],
        false,
        now,
        now,
    );
    assert_ne!(before.digest(), after.digest());
    assert_ne!(before.epoch(), after.epoch());
    let key = digest("room-1");
    assert_eq!(
        hrw_winner(key, before.nodes()),
        hrw_winner(key, after.nodes())
    );
}

#[test]
fn unchanged_candidates_do_not_advance_epoch() {
    let previous = PlacementView::bootstrap(node(1), Instant::now());
    let now = Instant::now();
    let candidates = [(node(1), 1), (node(2), 1)];
    let first = PlacementView::build(node(1), &previous, &candidates, false, now, now);
    let second = PlacementView::build(node(1), &first, &candidates, false, now, now);
    assert_eq!(first.epoch(), second.epoch());
}

#[test]
fn since_reflects_the_instant_the_current_view_was_published() {
    let local = node(1);
    let t0 = Instant::now();
    let bootstrap = PlacementView::bootstrap(local, t0);
    let t1 = t0 + Duration::from_millis(5);
    let published = PlacementView::build(local, &bootstrap, &[(local, 1)], false, t1, t1);
    assert_eq!(published.since(), t1);
    let t2 = t1 + Duration::from_millis(5);
    let unchanged = PlacementView::build(local, &published, &[(local, 1)], false, t2, t2);
    assert_eq!(unchanged.since(), t1);
}

#[test]
fn left_at_tracks_departure_and_clears_on_return() {
    let local = node(1);
    let t0 = Instant::now();
    let previous = PlacementView::bootstrap(local, t0);
    let with_peer =
        PlacementView::build(local, &previous, &[(local, 1), (node(2), 1)], false, t0, t0);
    assert_eq!(with_peer.left_at(node(2)), None);

    let t1 = t0 + Duration::from_millis(10);
    let without_peer = PlacementView::build(local, &with_peer, &[(local, 1)], false, t1, t1);
    assert_eq!(without_peer.left_at(node(2)), Some(t1));

    let t2 = t1 + Duration::from_millis(10);
    let rejoined = PlacementView::build(
        local,
        &without_peer,
        &[(local, 1), (node(2), 1)],
        false,
        t2,
        t2,
    );
    assert_eq!(rejoined.left_at(node(2)), None);
}

/// 候选集未变、仅从 degraded 恢复健康的那次构建同样会确认离开，且离开时刻取健康确认时刻。
#[test]
fn a_departure_seen_while_degraded_is_dated_by_the_next_healthy_view() {
    let local = node(1);
    let t0 = Instant::now();
    let previous = PlacementView::bootstrap(local, t0);
    let with_peer =
        PlacementView::build(local, &previous, &[(local, 1), (node(2), 1)], false, t0, t0);
    let t1 = t0 + Duration::from_millis(10);
    let degraded = PlacementView::build(local, &with_peer, &[(local, 1)], true, t1, t1);
    assert_eq!(degraded.left_at(node(2)), None);
    assert!(
        degraded
            .recently_left(t1 + Duration::from_secs(60))
            .any(|n| n == node(2))
    );

    let t2 = t1 + Duration::from_secs(2);
    let still_degraded = PlacementView::build(local, &degraded, &[(local, 1)], true, t2, t2);
    assert_eq!(still_degraded.left_at(node(2)), None);
    let healthy = PlacementView::build(local, &still_degraded, &[(local, 1)], false, t2, t2);
    assert_eq!(healthy.left_at(node(2)), Some(t2));
    assert!(healthy.recently_left(t2).any(|n| n == node(2)));
}

#[test]
fn recent_rolls_the_last_digests_newest_first() {
    let local = node(1);
    let now = Instant::now();
    let v0 = PlacementView::bootstrap(local, now);
    let v1 = PlacementView::build(local, &v0, &[(local, 1)], false, now, now);
    let v2 = PlacementView::build(local, &v1, &[(local, 1), (node(2), 1)], false, now, now);
    let v3 = PlacementView::build(
        local,
        &v2,
        &[(local, 1), (node(2), 1), (node(3), 1)],
        false,
        now,
        now,
    );
    assert_eq!(v3.recent()[0], v2.digest());
    assert_eq!(v3.recent()[1], v1.digest());
}

/// `DegradedReason` 各变体与指标编码索引一一对应，确保导出文本与快照往返一致。
#[test]
fn every_degraded_reason_survives_the_metric_round_trip() {
    use crate::fabric::DegradedReason;

    for reason in [
        DegradedReason::Empty,
        DegradedReason::OverLimit,
        DegradedReason::Quorum,
        DegradedReason::QuorumUndersized,
    ] {
        let metrics = PlacementMetrics::default();
        metrics.set_degraded_reason(Some(reason));
        assert_eq!(metrics.snapshot().degraded_reason, Some(reason));
        let rendered = metrics.render();
        assert_eq!(
            rendered
                .lines()
                .filter(|line| line.starts_with("kxed_placement_degraded_reason{")
                    && line.ends_with(" 1"))
                .count(),
            1,
            "{rendered}"
        );
    }
    let metrics = PlacementMetrics::default();
    metrics.set_degraded_reason(None);
    assert_eq!(metrics.snapshot().degraded_reason, None);
}
