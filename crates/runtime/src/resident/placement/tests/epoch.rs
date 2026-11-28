use super::*;

#[test]
fn verified_epoch_hit_skips_hrw_recheck() {
    // `local` 不在候选集内；返回 `Local` 证明直接命中了 `verified_epoch` 缓存而未重算 HRW。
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
fn view_change_invalidates_cached_verified_epoch() {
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

    // 新视图移除了 `local`，HRW 在剩余候选节点中选出新 owner，归属判定与目标选择来自同一次快照。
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
    // `verified_epoch` 缓存检查先于 `is_degraded()`，命中当前 epoch 的既有 slot 直接放行。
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
