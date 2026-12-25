//! `Cache::block` 与 `restore_lock` 在 Redis 后端上跨进程的行为：两个应用进程各有自己的 `Cache` 句柄，共用同一个前缀。

use super::{boot, harness, prefix};
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use kxed_plugins::cache::CacheError;
use std::time::Duration;

/// 另一个进程持有时 `block` 一直等；持有者释放后取到，等待期间别人拿不到。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn block_waits_for_a_lock_held_by_another_process() {
    let prefix = prefix("lock-block");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let held = a
        .try_lock("job", UNTESTED_LEASE)
        .await
        .unwrap()
        .expect("free");
    let waiter = tokio::spawn(async move { b.block("job", UNTESTED_LEASE, EVENT_LIMIT).await });
    assert!(held.release().await.unwrap());
    let taken = waiter.await.unwrap().expect("the released lock is taken");
    assert!(a.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none());
    assert!(taken.release().await.unwrap());
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// 持有者不释放时 `block` 在 `wait` 后返回 `LockTimeout`；锁到期后同一个 `block` 调用接手。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn block_times_out_then_takes_over_an_expired_lock() {
    let prefix = prefix("lock-timeout");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let held = a
        .try_lock("job", UNTESTED_LEASE)
        .await
        .unwrap()
        .expect("free");
    let outcome = b
        .block("job", UNTESTED_LEASE, Duration::from_millis(150))
        .await;
    assert_eq!(outcome.err(), Some(CacheError::LockTimeout));
    assert!(held.release().await.unwrap());

    let stale = a
        .try_lock("job", Duration::from_millis(100))
        .await
        .unwrap()
        .expect("free");
    let next = b.block("job", UNTESTED_LEASE, EVENT_LIMIT).await.unwrap();
    assert!(!stale.release().await.unwrap());
    assert!(next.release().await.unwrap());
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// 一个进程交出令牌并放弃句柄，锁仍被持有；另一个进程用令牌重建后释放，错误的令牌释放不了。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_lock_is_restored_and_released_in_another_process() {
    let prefix = prefix("lock-restore");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let owner = a
        .try_lock("job", UNTESTED_LEASE)
        .await
        .unwrap()
        .expect("free")
        .into_owner();
    assert!(b.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none());
    let stranger = b.restore_lock("job", "not-the-owner").unwrap();
    assert!(!stranger.release().await.unwrap());
    assert!(a.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none());
    assert!(
        b.restore_lock("job", owner)
            .unwrap()
            .release()
            .await
            .unwrap()
    );
    let again = a
        .try_lock("job", UNTESTED_LEASE)
        .await
        .unwrap()
        .expect("freed");
    assert!(again.release().await.unwrap());
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// Redis 原子续租只延长匹配令牌的锁；过期或被另一进程接管后返回 `false` 且不影响新持有者。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_renew_extends_only_the_owners_lock() {
    let prefix = prefix("lock-renew");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let held = a
        .try_lock("job", Duration::from_millis(120))
        .await
        .unwrap()
        .expect("free");
    let stranger = b.restore_lock("job", "not-the-owner").unwrap();
    assert!(!stranger.renew(UNTESTED_LEASE).await.unwrap());
    assert!(!stranger.release().await.unwrap());
    assert!(held.renew(Duration::from_millis(300)).await.unwrap());
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(b.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none());

    assert!(held.renew(Duration::from_millis(60)).await.unwrap());
    let next = b.block("job", UNTESTED_LEASE, EVENT_LIMIT).await.unwrap();
    assert!(!held.renew(UNTESTED_LEASE).await.unwrap());
    assert!(a.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none());
    assert!(next.release().await.unwrap());
    assert!(!held.release().await.unwrap());
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}
