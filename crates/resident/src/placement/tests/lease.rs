//! 放置租约的合同：`disabled` 恒放行、bootstrap 期不是「失效」、真正 primed
//! 过之后被冻结才计 `lease_expired`。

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
    // 零预算 deadline：真的会等待的话，`wait_primed` 只能靠 `remaining` 判定
    // 立即返回；这里第一次 poll 就拿到 `Ready(true)`，证明它压根没走到那一
    // 步——`disabled()` 构造时就已经 primed，不存在等待。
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

    // 从未 primed：两条查询路径都必须走 `Bootstrapping`，不能碰
    // `kxed_placement_lease_expired_total`——那个计数器专属于「曾经就绪、
    // 之后被冻结」。
    assert_eq!(
        state.locate_new(&key, Instant::now()),
        Locate::Bootstrapping
    );
    assert_eq!(
        state.locate_existing(&key, &verified_epoch, Instant::now()),
        Locate::Bootstrapping
    );
    assert_eq!(state.metrics().snapshot().lease_expired_total, 0);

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
    assert_eq!(state.metrics().snapshot().lease_expired_total, 1);
}
