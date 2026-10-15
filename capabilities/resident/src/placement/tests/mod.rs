mod commit;
mod departures;
mod lease;

use super::*;
use kxed_fabric::placement::{hrw_winner, key_digest};

fn node(id: u128) -> NodeId {
    NodeId(id)
}

fn digest(id: &str) -> [u8; 16] {
    key_digest("kxed.resident.tests.placement", id)
}

impl PlacementState {
    /// 测试专用：跳过 watch loop 与真实候选集，`locate_new`/`locate_existing`
    /// 恒定返回 `Foreign(target)`；`crate::reference::tests` 用它在不依赖真
    /// 实 gossip 收敛的前提下确定性地驱动远端路由、重定向与超时合同。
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

    /// 测试专用：发布一份只有 `candidate` 一个成员的视图并立即让租约生效；
    /// `candidate == local` 时判定为 `Local`，否则为 `Foreign(candidate)`。
    pub(crate) fn publish_single(&self, local: NodeId, candidate: NodeId) {
        let now = Instant::now();
        // 必须相对「真正的上一份视图」构建，而不是每次都相对一个新
        // bootstrap——否则连续两次调用各自算出 epoch = 1，`verified_epoch`
        // 记忆化会把第二次调用误判成命中同一个 epoch。
        let view = PlacementView::build(local, &self.view(), &[(candidate, 1)], false, now, now);
        self.publish(view);
        self.refresh_lease(now, Duration::from_secs(3600));
    }

    /// 测试专用：让租约立即失效，不动视图也不推进代次。等价于「本进程被冻结
    /// 得足够久」，用来在没有 watch loop 的白盒用例里构造陈旧 owner。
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
fn verified_epoch_hit_skips_hrw_recheck() {
    // local 不在候选集里：如果 locate_existing 真的重新算了一遍 HRW，结果
    // 只会是 Foreign。返回 Local 就是「命中记忆化、根本没碰 HRW」的直接证据。
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let view = PlacementView::build(
        local,
        &PlacementView::bootstrap(local, now),
        &[(node(2), 1), (node(3), 1)],
        false,
        now,
        now,
    );
    state.publish(view);
    state.refresh_lease(now, Duration::from_secs(3));
    let verified_epoch = AtomicU64::new(view.epoch());
    assert!(matches!(
        state.locate_existing(&digest("room-1"), &verified_epoch, now),
        Locate::Local(_)
    ));
}

#[test]
fn view_change_invalidates_previously_verified_epoch() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let owning = PlacementView::build(
        local,
        &PlacementView::bootstrap(local, now),
        &[(local, 1), (node(2), 1)],
        false,
        now,
        now,
    );
    state.publish(owning);
    state.refresh_lease(now, Duration::from_secs(3));
    let verified_epoch = AtomicU64::new(owning.epoch());
    let key = digest("room-1");
    assert!(matches!(
        state.locate_existing(&key, &verified_epoch, now),
        Locate::Local(_)
    ));

    // 视图变化，且新视图里 local 不再是候选，HRW 会在剩下的节点里选出一个
    // 新 owner——判定与选目标必须来自同一次快照，这里直接断言选中的节点。
    let foreign = PlacementView::build(
        local,
        &owning,
        &[(node(2), 1), (node(3), 1)],
        false,
        now,
        now,
    );
    state.publish(foreign);
    assert_ne!(foreign.epoch(), owning.epoch());
    let expected = hrw_winner(key, &[node(2), node(3)]).expect("non-empty candidates");
    assert_eq!(
        state.locate_existing(&key, &verified_epoch, now),
        Locate::Foreign(expected)
    );
}

#[test]
fn degraded_rejects_cold_activation_but_not_an_already_verified_epoch() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let owning = PlacementView::build(
        local,
        &PlacementView::bootstrap(local, now),
        &[(local, 1)],
        false,
        now,
        now,
    );
    state.publish(owning);
    state.refresh_lease(now, Duration::from_secs(3));
    let key = digest("room-1");
    let verified_epoch = AtomicU64::new(owning.epoch());

    let degraded = PlacementView::build(local, &owning, &[], true, now, now);
    assert!(degraded.is_degraded());
    state.publish(degraded);
    assert_eq!(state.locate_new(&key, now), Locate::Degraded);
    // 进入 degraded 本身也是一次视图变化，epoch 会前进；模拟一个「碰巧已经
    // 在这个 epoch 上验证过」的 slot，用它证明记忆化命中发生在 degraded 检
    // 查之前——命中就不会再触发新的冷激活或 HRW 重算。
    verified_epoch.store(degraded.epoch(), Ordering::Release);
    assert!(matches!(
        state.locate_existing(&key, &verified_epoch, now),
        Locate::Local(_)
    ));
}

#[test]
fn degraded_denies_re_verification_of_a_stale_epoch() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let owning = PlacementView::build(
        local,
        &PlacementView::bootstrap(local, now),
        &[(local, 1), (node(2), 1)],
        false,
        now,
        now,
    );
    state.publish(owning);
    state.refresh_lease(now, Duration::from_secs(3));
    let key = digest("room-1");
    let verified_epoch = AtomicU64::new(owning.epoch());

    let bumped = PlacementView::build(local, &owning, &[(local, 1), (node(2), 2)], false, now, now);
    let degraded = PlacementView::build(local, &bumped, &[], true, now, now);
    assert_ne!(degraded.epoch(), owning.epoch());
    state.publish(degraded);
    assert_eq!(
        state.locate_existing(&key, &verified_epoch, now),
        Locate::Degraded
    );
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

/// 候选集不变、只是 degraded 翻假的那次重建也要确认离开，离开时刻取确认时刻而不是 degraded 期间看到的时刻。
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
    assert!(degraded
        .recently_left(t1 + Duration::from_secs(60))
        .any(|n| n == node(2)));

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

/// `DegradedReason` 与指标索引是一对一往返：新增变体若只补了 index 而漏了反向
/// 映射，`degraded_reason` 会读回错误的原因，运维据此做出相反的判断。
#[test]
fn every_degraded_reason_survives_the_metric_round_trip() {
    use kxed_fabric::DegradedReason;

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
