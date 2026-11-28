//! 放置租约单测：`disabled` 恒定放行、启动初期返回 `Bootstrapping`，以及首次就绪后发生过期时计入 `lease_expire_total`。

use super::*;

#[tokio::test(start_paused = true)]
async fn lease_expiry_denies_admit_for_new_and_existing() {
    let local = node(1);
    let now = Instant::now();
    let state = PlacementState::clustered(local, now);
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
    assert!(matches!(
        state.locate_existing(&key, &verified_epoch, Instant::now()),
        Locate::Local(_)
    ));

    tokio::time::advance(Duration::from_secs(4)).await;
    let frozen_wakeup = Instant::now();
    assert_eq!(state.locate_new(&key, frozen_wakeup), Locate::LeaseExpired);
    assert_eq!(
        state.locate_existing(&key, &verified_epoch, frozen_wakeup),
        Locate::LeaseExpired
    );
}

#[test]
fn disabled_state_always_admits() {
    let state = PlacementState::disabled();
    let now = Instant::now();
    let key = digest("room-1");
    assert_eq!(state.locate_new(&key, now), Locate::Local(0));
    let verified_epoch = AtomicU64::new(0);
    assert_eq!(
        state.locate_existing(&key, &verified_epoch, now),
        Locate::Local(0)
    );
}

#[tokio::test]
async fn disabled_state_wait_primed_never_blocks() {
    let state = PlacementState::disabled();
    // `disabled()` 构造时 `primed` 已为真，首次轮询即直接返回 `Ready(true)`。
    let fut = state.wait_primed(Instant::now());
    let mut fut = std::pin::pin!(fut);
    assert_eq!(
        futures_util::poll!(fut.as_mut()),
        std::task::Poll::Ready(true)
    );
}

#[tokio::test(start_paused = true)]
async fn bootstrapping_does_not_increment_lease_expired_metric() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let key = digest("room-1");
    let verified_epoch = AtomicU64::new(0);

    // 尚未完成首次续约时返回 `Bootstrapping`，不计入专用于就绪后过期的 `kxed_placement_lease_expire_total`。
    assert_eq!(
        state.locate_new(&key, Instant::now()),
        Locate::Bootstrapping
    );
    assert_eq!(
        state.locate_existing(&key, &verified_epoch, Instant::now()),
        Locate::Bootstrapping
    );
    assert_eq!(state.metrics().snapshot().lease_expire_total, 0);

    // 真正 primed 过、随后再被冻结，才是这个计数器该记的场景。
    let owning = PlacementView::build(
        local,
        &PlacementView::bootstrap(local, Instant::now()),
        &[(local, 1)],
        false,
        Instant::now(),
        Instant::now(),
    );
    state.publish(owning);
    state.refresh_lease(Instant::now(), Duration::from_secs(3));
    tokio::time::advance(Duration::from_secs(4)).await;
    assert_eq!(state.locate_new(&key, Instant::now()), Locate::LeaseExpired);
    assert_eq!(state.metrics().snapshot().lease_expire_total, 1);
}

/// 对端时钟领先触发本机租约立即撤销，后续续约推进至新代次，先前代次的激活保持失效。
#[tokio::test(start_paused = true)]
async fn a_revoked_lease_denies_admission_until_a_refresh_and_starts_a_new_generation() {
    let local = node(1);
    let now = Instant::now();
    let state = PlacementState::clustered(local, now);
    state.publish(PlacementView::build(
        local,
        &PlacementView::bootstrap(local, now),
        &[(local, 1)],
        false,
        now,
        now,
    ));
    state.refresh_lease(now, Duration::from_secs(3));
    let generation = state.lease_generation();
    assert!(state.lease_held(generation, now));
    assert!(!state.lease_lapsed(now));

    state.revoke_lease();
    assert!(!state.lease_held(generation, now));
    assert!(state.lease_lapsed(now));
    assert_eq!(
        state.locate_new(&digest("room-1"), now),
        Locate::LeaseExpired
    );

    state.refresh_lease(now, Duration::from_secs(3));
    assert!(!state.lease_held(generation, now));
    assert!(state.lease_held(state.lease_generation(), now));
}
