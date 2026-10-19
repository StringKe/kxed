use super::primitives::{cache_with, until};
use super::*;
use kxed_core::testing::UNTESTED_LEASE as HELD;
use std::time::Duration;

/// 持有期间别人取不到；`release` 之后同一个 key 立即可以再取，命令跑完不必等 `ttl`。
#[tokio::test]
async fn a_released_lock_can_be_taken_again_at_once() {
    let cache = cache_with(&[]);
    let first = cache.try_lock("job", HELD).await.unwrap().expect("free");
    assert_eq!(first.key(), "job");
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    assert!(first.release().await.unwrap());
    let second = cache
        .try_lock("job", HELD)
        .await
        .unwrap()
        .expect("released");
    assert!(second.release().await.unwrap());
}

/// 到期后别人取得的锁不会被前一个持有者的 `release` 删掉。
#[tokio::test(flavor = "multi_thread")]
async fn an_expired_holder_cannot_release_the_next_holder() {
    let cache = cache_with(&[]);
    let stale = cache
        .try_lock("job", Duration::from_millis(50))
        .await
        .unwrap()
        .expect("free");
    let mut next = None;
    until("the expired lock to be taken", async || {
        next = cache.try_lock("job", HELD).await.unwrap();
        next.is_some()
    })
    .await;
    assert!(!stale.release().await.unwrap());
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    assert!(next.unwrap().release().await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_attempts_admit_exactly_one_holder() {
    let cache = cache_with(&[]);
    let attempts = (0..16).map(|_| {
        let cache = cache.clone();
        tokio::spawn(async move { cache.try_lock("race", HELD).await.unwrap() })
    });
    let mut holders = Vec::new();
    for attempt in attempts.collect::<Vec<_>>() {
        holders.extend(attempt.await.unwrap());
    }
    assert_eq!(holders.len(), 1);
}

/// 没有 `release` 就被丢弃的锁（`?` 提前返回、panic）由 drop 补上释放。
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_lock_is_released() {
    let cache = cache_with(&[]);
    drop(cache.try_lock("job", HELD).await.unwrap().expect("free"));
    until("the dropped lock to be released", async || {
        cache.try_lock("job", HELD).await.unwrap().is_some()
    })
    .await;
}

#[tokio::test]
async fn an_oversized_key_is_rejected() {
    let cache = cache_with(&[]);
    let key = "k".repeat(MAX_KEY_BYTES + 1);
    assert!(matches!(
        cache.try_lock(key, HELD).await,
        Err(CacheError::KeyTooLarge)
    ));
}
