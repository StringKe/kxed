//! 进程内锁表有界：到期条目在下一次取锁时按到期顺序弹出，满表时新 key 的取锁返回 `Unavailable`，不越过上限。

use super::command_warning::Warnings;
use super::*;
use crate::cache::lock::{LocalLocks, MAX_LOCAL_LOCKS};
use kxed_core::testing::UNTESTED_LEASE as HELD;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const SHORT: Duration = Duration::from_millis(1);

fn key(index: usize) -> CacheKey {
    CacheKey::from(format!("job:{index}"))
}

#[test]
fn expired_locks_leave_the_table_on_the_next_lock() {
    let locks = LocalLocks::default();
    let start = Instant::now();
    for index in 0..100 {
        assert_eq!(locks.lock_at(key(index), "a", SHORT, start), Ok(true));
    }
    assert_eq!(locks.lock_at(key(0), "b", HELD, start), Ok(false));
    assert_eq!(locks.counts(), (100, 100));
    let later = start + SHORT;
    assert_eq!(locks.lock_at(key(0), "b", HELD, later), Ok(true));
    assert_eq!(locks.counts(), (1, 1));
    assert!(locks.unlock_at(&key(0), "b", later));
    assert_eq!(locks.counts(), (0, 0));
}

/// 自己的锁已到期但还没被清掉时，`unlock` 清掉它并返回 `false`；别人的令牌删不掉锁。
#[test]
fn unlock_removes_only_the_owner_and_reports_expiry() {
    let locks = LocalLocks::default();
    let start = Instant::now();
    assert_eq!(locks.lock_at(key(1), "a", SHORT, start), Ok(true));
    assert!(!locks.unlock_at(&key(1), "b", start));
    assert!(!locks.unlock_at(&key(2), "a", start));
    assert_eq!(locks.counts(), (1, 1));
    assert!(!locks.unlock_at(&key(1), "a", start + SHORT));
    assert_eq!(locks.counts(), (0, 0));
}

/// 期限超出 `Instant` 可表示范围的锁不进到期索引，不会被清掉，`unlock` 照常删除。
#[test]
fn a_lock_beyond_the_clock_range_never_expires() {
    let locks = LocalLocks::default();
    let start = Instant::now();
    assert_eq!(locks.lock_at(key(1), "a", Duration::MAX, start), Ok(true));
    assert_eq!(locks.counts(), (1, 0));
    assert_eq!(locks.lock_at(key(1), "b", HELD, start + HELD), Ok(false));
    assert!(locks.unlock_at(&key(1), "a", start + HELD));
    assert_eq!(locks.counts(), (0, 0));
}

/// 续租只延长仍归自己且未过期的锁并更新到期索引；失配不动他人锁，已过期时清掉自己的条目并返回 `false`。
#[test]
fn renew_extends_live_owner_rejects_strangers_and_clears_expired_entry() {
    let locks = LocalLocks::default();
    let start = Instant::now();
    let extend = Duration::from_millis(20);
    assert_eq!(locks.lock_at(key(1), "a", SHORT, start), Ok(true));
    assert!(!locks.renew_at(&key(1), "b", extend, start));
    assert!(!locks.renew_at(&key(2), "a", extend, start));
    assert_eq!(locks.counts(), (1, 1));

    assert!(locks.renew_at(&key(1), "a", extend, start));
    assert_eq!(locks.counts(), (1, 1));
    assert_eq!(locks.lock_at(key(1), "b", HELD, start + SHORT), Ok(false));

    assert!(locks.renew_at(&key(1), "a", Duration::MAX, start + SHORT));
    assert_eq!(locks.counts(), (1, 0));
    assert!(locks.renew_at(&key(1), "a", SHORT, start + SHORT));
    assert_eq!(locks.counts(), (1, 1));

    let expired = start + SHORT + SHORT;
    assert!(!locks.renew_at(&key(1), "a", extend, expired));
    assert_eq!(locks.counts(), (0, 0));
}

/// 满表只拒绝新 key，且每次满表只写一条 warn；释放或到期腾出位置后照常取锁。
#[test]
fn a_full_table_rejects_new_keys_until_a_lock_ends() {
    let count = Arc::new(AtomicUsize::new(0));
    let _subscriber =
        tracing::subscriber::set_default(Warnings("lock table is full", count.clone()));
    let locks = LocalLocks::default();
    let start = Instant::now();
    for index in 0..MAX_LOCAL_LOCKS {
        assert_eq!(locks.lock_at(key(index), "a", SHORT, start), Ok(true));
    }
    let extra = key(MAX_LOCAL_LOCKS);
    assert_eq!(
        locks.lock_at(extra.clone(), "b", HELD, start),
        Err(CacheError::Unavailable)
    );
    assert_eq!(
        locks.lock_at(extra.clone(), "b", HELD, start),
        Err(CacheError::Unavailable)
    );
    assert_eq!(locks.lock_at(key(0), "b", HELD, start), Ok(false));
    assert_eq!(count.load(Ordering::SeqCst), 1);

    assert!(locks.unlock_at(&key(0), "a", start));
    assert_eq!(locks.lock_at(extra.clone(), "b", HELD, start), Ok(true));
    assert_eq!(
        locks.lock_at(key(0), "b", HELD, start),
        Err(CacheError::Unavailable)
    );
    assert_eq!(count.load(Ordering::SeqCst), 2);

    assert_eq!(locks.lock_at(key(0), "b", HELD, start + SHORT), Ok(true));
    assert_eq!(locks.counts(), (2, 2));
}

/// 经 `Cache` 句柄取锁时满表的 `Unavailable` 原样传给调用方，`run_exclusive` 不调用 `work`。
#[tokio::test]
async fn a_full_table_surfaces_as_unavailable_through_the_handle() {
    let cache = super::primitives::cache_with(&[]);
    let mut held = Vec::with_capacity(MAX_LOCAL_LOCKS);
    for index in 0..MAX_LOCAL_LOCKS {
        held.push(
            cache
                .try_lock(key(index), HELD)
                .await
                .unwrap()
                .expect("free"),
        );
    }
    assert_eq!(
        cache.try_lock("extra", HELD).await.err(),
        Some(CacheError::Unavailable)
    );
    let outcome = cache
        .run_exclusive("extra", HELD, || async { Ok::<_, CacheError>(()) })
        .await;
    assert_eq!(outcome, Err(CacheError::Unavailable));
    drop(held.pop());
    assert!(cache.try_lock("extra", HELD).await.unwrap().is_some());
}
