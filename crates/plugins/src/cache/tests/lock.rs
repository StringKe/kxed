use super::primitives::{cache_with, until};
use super::*;
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE as HELD};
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

/// 锁不在有界的缓存值里：写满到只剩一条的容量也挤不掉它。
#[tokio::test]
async fn a_full_cache_does_not_evict_a_lock() {
    let cache = cache_with(&[("cache.max_entries", "1")]);
    let held = cache.try_lock("job", HELD).await.unwrap().expect("free");
    for index in 0..64 {
        cache
            .insert(format!("value:{index}"), &b"v"[..])
            .await
            .unwrap();
    }
    assert!(cache.memory_usage().await.unwrap().entries <= 1);
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    assert!(held.release().await.unwrap());
}

/// `time_to_idle` 只作用于缓存值：同一配置下的缓存值已经空闲到期，锁仍保持到自己的 `ttl`。见证值按条目数观察，读取会给它续期。
#[tokio::test(flavor = "multi_thread")]
async fn time_to_idle_does_not_shorten_a_lock() {
    let cache = cache_with(&[("cache.time_to_idle", "1s")]);
    let held = cache.try_lock("job", HELD).await.unwrap().expect("free");
    cache.insert("witness", &b"v"[..]).await.unwrap();
    assert_eq!(cache.memory_usage().await.unwrap().entries, 1);
    until("the idle witness to expire", async || {
        cache.memory_usage().await.unwrap().entries == 0
    })
    .await;
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    assert!(held.release().await.unwrap());
}

/// 失效缓存值不释放锁，释放锁只有 `release`。
#[tokio::test]
async fn invalidation_does_not_release_a_lock() {
    let cache = cache_with(&[]);
    let held = cache.try_lock("job", HELD).await.unwrap().expect("free");
    cache.invalidate("job").await.unwrap();
    cache.invalidate_all().await.unwrap();
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    assert!(held.release().await.unwrap());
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

/// 持有者释放后，正在等待的 `block` 取到锁；等待期间锁一直在持有者手里。
#[tokio::test(flavor = "multi_thread")]
async fn block_takes_the_lock_once_the_holder_releases() {
    let cache = cache_with(&[]);
    let held = cache.try_lock("job", HELD).await.unwrap().expect("free");
    let waiter = {
        let cache = cache.clone();
        tokio::spawn(async move { cache.block("job", HELD, EVENT_LIMIT).await })
    };
    assert!(held.release().await.unwrap());
    let taken = waiter.await.unwrap().expect("the released lock is taken");
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    assert!(taken.release().await.unwrap());
}

/// 持有者崩溃不释放时，`block` 在锁的 `ttl` 到期后接手。
#[tokio::test(flavor = "multi_thread")]
async fn block_takes_over_after_the_holder_ttl() {
    let cache = cache_with(&[]);
    let stale = cache
        .try_lock("job", Duration::from_millis(50))
        .await
        .unwrap()
        .expect("free");
    let next = cache.block("job", HELD, EVENT_LIMIT).await.unwrap();
    assert!(!stale.release().await.unwrap());
    assert!(next.release().await.unwrap());
}

/// `wait` 内锁一直被持有时返回 `LockTimeout`，持有者不受影响；`wait` 为零只尝试一次。
#[tokio::test]
async fn block_times_out_while_the_lock_stays_held() {
    let cache = cache_with(&[]);
    let held = cache.try_lock("job", HELD).await.unwrap().expect("free");
    for wait in [Duration::from_millis(120), Duration::ZERO] {
        assert!(matches!(
            cache.block("job", HELD, wait).await,
            Err(CacheError::LockTimeout)
        ));
    }
    assert!(held.release().await.unwrap());
    let free = cache.block("job", HELD, Duration::ZERO).await.unwrap();
    assert!(free.release().await.unwrap());
}

#[tokio::test]
async fn block_returns_the_lock_errors_at_once() {
    let cache = cache_with(&[]);
    let key = "k".repeat(MAX_KEY_BYTES + 1);
    assert!(matches!(
        cache.block(key, HELD, HELD).await,
        Err(CacheError::KeyTooLarge)
    ));
}

/// `into_owner` 放弃句柄但不释放锁；`restore_lock` 用令牌重建的句柄可以释放，错误的令牌释放不了。
#[tokio::test]
async fn a_restored_lock_releases_the_original() {
    let cache = cache_with(&[]);
    let owner = cache
        .try_lock("job", HELD)
        .await
        .unwrap()
        .expect("free")
        .into_owner();
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    let stranger = cache.restore_lock("job", "not-the-owner").unwrap();
    assert!(!stranger.release().await.unwrap());
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    let restored = cache.restore_lock("job", owner).unwrap();
    assert!(restored.release().await.unwrap());
    let again = cache.try_lock("job", HELD).await.unwrap().expect("freed");
    assert!(again.release().await.unwrap());
}

/// 锁已到期时重建的句柄 `release` 返回 `false`，不动后来者的锁；重建的句柄被丢弃同样补释放。
#[tokio::test(flavor = "multi_thread")]
async fn a_restored_lock_follows_the_release_rules() {
    let cache = cache_with(&[]);
    let owner = cache
        .try_lock("job", Duration::from_millis(50))
        .await
        .unwrap()
        .expect("free")
        .into_owner();
    let next = cache.block("job", HELD, EVENT_LIMIT).await.unwrap();
    assert!(
        !cache
            .restore_lock("job", owner)
            .unwrap()
            .release()
            .await
            .unwrap()
    );
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    drop(cache.restore_lock("job", next.into_owner()).unwrap());
    until("the dropped restored lock to be released", async || {
        cache.try_lock("job", HELD).await.unwrap().is_some()
    })
    .await;
}

#[tokio::test]
async fn restoring_an_oversized_key_is_rejected() {
    let cache = cache_with(&[]);
    let key = "k".repeat(MAX_KEY_BYTES + 1);
    assert!(matches!(
        cache.restore_lock(key, "owner"),
        Err(CacheError::KeyTooLarge)
    ));
}

/// 续租在持有期内成功延长租约；过期或被后来者接管后返回 `false` 且不影响新持有者。
#[tokio::test(flavor = "multi_thread")]
async fn renew_extends_held_lock_and_rejects_expired_or_replaced_holder() {
    let cache = cache_with(&[]);
    let first = cache
        .try_lock("job", Duration::from_millis(80))
        .await
        .unwrap()
        .expect("free");
    assert!(first.renew(Duration::from_millis(200)).await.unwrap());
    tokio::time::sleep(Duration::from_millis(110)).await;
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());

    assert!(first.renew(Duration::from_millis(40)).await.unwrap());
    let mut next = None;
    until("the renewed lock to expire and be replaced", async || {
        next = cache.try_lock("job", HELD).await.unwrap();
        next.is_some()
    })
    .await;
    assert!(!first.renew(HELD).await.unwrap());
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    assert!(next.unwrap().release().await.unwrap());
}

/// 后台续租守卫按 `ttl / 3` 持续保活；守卫丢弃后停止续租，锁被外部释放时守卫通过 `lost` 通知失锁。
#[tokio::test(flavor = "multi_thread")]
async fn background_renewal_keeps_lock_alive_and_signals_loss() {
    let cache = cache_with(&[]);
    let ttl = Duration::from_millis(90);
    let held = cache.try_lock("job", ttl).await.unwrap().expect("free");
    let renewal = held.spawn_renewal(ttl);
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert!(!renewal.is_lost());
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());

    // 丢弃守卫后不再续租，短租约自然到期。
    drop(renewal);
    let next = cache.block("job", HELD, EVENT_LIMIT).await.unwrap();
    assert!(!held.release().await.unwrap());
    assert!(next.release().await.unwrap());

    // 另一持有者用相同令牌释放锁后，续租任务下次续租收到 `false` 并立刻发出失锁信号。
    let owner = cache
        .try_lock("job-lost", ttl)
        .await
        .unwrap()
        .expect("free")
        .into_owner();
    let watched = cache.restore_lock("job-lost", owner.clone()).unwrap();
    let renewal = watched.spawn_renewal(ttl);
    assert!(
        cache
            .restore_lock("job-lost", owner)
            .unwrap()
            .release()
            .await
            .unwrap()
    );
    tokio::time::timeout(EVENT_LIMIT, renewal.lost())
        .await
        .expect("renewal must observe lock loss within EVENT_LIMIT");
    assert!(renewal.is_lost());
    drop(renewal);
    let _ = watched.release().await;
}
