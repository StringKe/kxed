use super::{DistributedLock, RedisConfig, RedisError};
use kxed_core::crypto::AppConfig;
use kxed_core::ConfigLoader;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn app_config_with_slug(slug: Option<&str>) -> Arc<AppConfig> {
    let mut loader = ConfigLoader::testing();
    if let Some(slug) = slug {
        loader = loader.with_override("app.slug", slug).unwrap();
    }
    loader.load().unwrap().config::<AppConfig>().unwrap()
}

#[tokio::test]
async fn distributed_lock_enforces_mutual_exclusion_non_reentrancy_and_unique_tokens() {
    let lock = DistributedLock::in_memory().with_namespace("outbox");
    assert_eq!(lock.key_prefix(), "outbox:lock");

    let lease1 = lock
        .try_acquire("relay", Duration::from_secs(30))
        .await
        .unwrap()
        .expect("first acquire should succeed");
    assert_eq!(lease1.key(), "relay");
    assert_eq!(lease1.token().len(), 32);

    assert!(
        lock.try_acquire("relay", Duration::from_secs(30))
            .await
            .unwrap()
            .is_none(),
        "reentrant acquire on the same key must be rejected"
    );

    let first_token = lease1.token().to_owned();
    assert!(lease1.release().await.unwrap());

    let lease2 = lock
        .try_acquire("relay", Duration::from_secs(30))
        .await
        .unwrap()
        .expect("reacquire after release should succeed");
    assert_ne!(first_token, lease2.token());
    assert!(lease2.release().await.unwrap());
}

#[tokio::test(start_paused = true)]
async fn expired_lease_cannot_release_or_extend_new_holders_lock() {
    let lock = DistributedLock::in_memory();

    let lease1 = lock
        .try_acquire("cron:billing", Duration::from_secs(5))
        .await
        .unwrap()
        .expect("holder 1 acquires");

    tokio::time::advance(Duration::from_secs(6)).await;

    let lease2 = lock
        .try_acquire("cron:billing", Duration::from_secs(10))
        .await
        .unwrap()
        .expect("holder 2 acquires after holder 1 expired");
    assert_ne!(lease1.token(), lease2.token());

    assert!(
        !lease1.extend(Duration::from_secs(30)).await.unwrap(),
        "expired holder 1 must not extend holder 2's lock"
    );
    assert!(
        !lease1.release().await.unwrap(),
        "expired holder 1 must not delete holder 2's lock"
    );

    assert!(
        lock.try_acquire("cron:billing", Duration::from_secs(10))
            .await
            .unwrap()
            .is_none(),
        "holder 2's lock must remain intact"
    );
    assert!(lease2.extend(Duration::from_secs(20)).await.unwrap());
    assert!(lease2.release().await.unwrap());
}

#[tokio::test(start_paused = true)]
async fn lease_extend_keeps_lock_alive_past_initial_ttl_and_fails_once_expired() {
    let lock = DistributedLock::in_memory();

    let lease = lock
        .try_acquire("job:sync", Duration::from_secs(5))
        .await
        .unwrap()
        .expect("initial acquire");

    tokio::time::advance(Duration::from_secs(4)).await;
    assert!(lease.extend(Duration::from_secs(10)).await.unwrap());

    tokio::time::advance(Duration::from_secs(6)).await;
    assert!(
        lock.try_acquire("job:sync", Duration::from_secs(5))
            .await
            .unwrap()
            .is_none(),
        "extended lease should still hold the lock past initial ttl"
    );

    tokio::time::advance(Duration::from_secs(5)).await;
    assert!(
        !lease.extend(Duration::from_secs(10)).await.unwrap(),
        "extend after ttl expiry must report false"
    );
    assert!(!lease.release().await.unwrap());
}

#[tokio::test(start_paused = true)]
async fn dropped_lease_releases_safely_without_affecting_new_holder() {
    let lock = DistributedLock::in_memory();

    {
        let _lease = lock
            .try_acquire("drop:immediate", Duration::from_secs(30))
            .await
            .unwrap()
            .expect("acquire");
    }
    let reacquired = lock
        .try_acquire("drop:immediate", Duration::from_secs(30))
        .await
        .unwrap()
        .expect("drop should have released the lock");
    assert!(reacquired.release().await.unwrap());

    let lease1 = lock
        .try_acquire("drop:expired", Duration::from_secs(5))
        .await
        .unwrap()
        .expect("holder 1");
    tokio::time::advance(Duration::from_secs(6)).await;
    let lease2 = lock
        .try_acquire("drop:expired", Duration::from_secs(10))
        .await
        .unwrap()
        .expect("holder 2");
    drop(lease1);
    assert!(
        lock.try_acquire("drop:expired", Duration::from_secs(10))
            .await
            .unwrap()
            .is_none(),
        "dropping expired lease1 must not release lease2"
    );
    assert!(lease2.release().await.unwrap());
}

#[tokio::test]
async fn with_lock_runs_future_once_and_releases_after_completion() {
    let lock = DistributedLock::in_memory();
    let runs = Arc::new(AtomicUsize::new(0));

    let counter = runs.clone();
    let outcome = lock
        .with_lock("outbox:batch", Duration::from_secs(30), async move {
            counter.fetch_add(1, Ordering::SeqCst);
            42_u32
        })
        .await
        .unwrap();
    assert_eq!(outcome, Some(42));
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    let held = lock
        .try_acquire("outbox:batch", Duration::from_secs(30))
        .await
        .unwrap()
        .expect("lock must be released after with_lock finishes");

    let counter = runs.clone();
    let skipped = lock
        .with_lock("outbox:batch", Duration::from_secs(30), async move {
            counter.fetch_add(1, Ordering::SeqCst);
            99_u32
        })
        .await
        .unwrap();
    assert_eq!(skipped, None);
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    assert!(held.release().await.unwrap());
}

#[tokio::test]
async fn distributed_lock_rejects_empty_key_and_zero_ttl() {
    let lock = DistributedLock::in_memory();
    assert!(matches!(
        lock.try_acquire("", Duration::from_secs(5)).await,
        Err(RedisError::Rejected)
    ));
    assert!(matches!(
        lock.try_acquire("k", Duration::ZERO).await,
        Err(RedisError::Rejected)
    ));
    let lease = lock
        .try_acquire("valid", Duration::from_secs(5))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        lease.extend(Duration::ZERO).await,
        Err(RedisError::Rejected)
    );
    assert!(lease.release().await.unwrap());
}

#[tokio::test]
async fn distributed_lock_reuses_app_namespace_prefix() {
    let repo = ConfigLoader::testing()
        .with_override("redis.url", "redis://127.0.0.1:6379")
        .unwrap()
        .load()
        .unwrap();
    let redis_cfg = repo.config::<RedisConfig>().unwrap();
    let pool = redis_cfg
        .build_pool(redis_cfg.client_config().await.unwrap())
        .unwrap();

    assert_eq!(
        DistributedLock::for_app(pool.clone(), &app_config_with_slug(None)).key_prefix(),
        "kxed:lock"
    );
    assert_eq!(
        DistributedLock::for_app(pool.clone(), &app_config_with_slug(Some("billing"))).key_prefix(),
        "billing:lock"
    );
    assert_eq!(
        DistributedLock::new(pool)
            .with_key_prefix("custom:lk:")
            .key_prefix(),
        "custom:lk"
    );
}

#[tokio::test]
#[ignore = "requires a running Redis server at KXED_TEST_REDIS_URL or redis://127.0.0.1:6379"]
async fn real_redis_distributed_lock_end_to_end() {
    use fred::prelude::ClientLike;

    let url = std::env::var("KXED_TEST_REDIS_URL")
        .unwrap_or_else(|_| "redis://127.0.0.1:6379".to_owned());
    let repo = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .load()
        .unwrap();
    let cfg = repo.config::<RedisConfig>().unwrap();
    let pool = cfg.build_pool(cfg.client_config().await.unwrap()).unwrap();
    let _conn = pool.connect();
    pool.wait_for_connect().await.unwrap();

    let suffix = format!("lk-test-{}", std::process::id());
    let lock = DistributedLock::new(pool.clone()).with_namespace(&suffix);
    let lease1 = lock
        .try_acquire("outbox", Duration::from_millis(250))
        .await
        .unwrap()
        .expect("holder 1 acquires");
    assert!(lock
        .try_acquire("outbox", Duration::from_millis(250))
        .await
        .unwrap()
        .is_none());
    assert!(lease1.extend(Duration::from_millis(300)).await.unwrap());

    tokio::time::sleep(Duration::from_millis(400)).await;
    let lease2 = lock
        .try_acquire("outbox", Duration::from_secs(5))
        .await
        .unwrap()
        .expect("holder 2 acquires after expiry");
    assert!(!lease1.extend(Duration::from_secs(5)).await.unwrap());
    assert!(!lease1.release().await.unwrap());
    assert!(lease2.release().await.unwrap());

    let value = lock
        .with_lock("outbox", Duration::from_secs(5), async { "delivered" })
        .await
        .unwrap();
    assert_eq!(value, Some("delivered"));

    let _ = pool.quit().await;
}

#[tokio::test]
async fn proptest_lock_arbitrary_durations_never_panic() {
    use crate::proptest_support::Rng;

    let lock = DistributedLock::in_memory();
    for duration in [Duration::ZERO, Duration::from_secs(u64::MAX), Duration::MAX] {
        assert!(matches!(
            lock.try_acquire("edge", duration).await,
            Err(RedisError::Rejected)
        ));
    }

    let max_i64_ms = Duration::from_millis(i64::MAX as u64);
    match lock.try_acquire("edge:i64max", max_i64_ms).await {
        Ok(Some(lease)) => assert!(lease.release().await.unwrap()),
        Err(RedisError::Rejected) => {}
        other => panic!("unexpected result for i64::MAX ms: {other:?}"),
    }

    let sub_ms = lock
        .try_acquire("edge:1ns", Duration::from_nanos(1))
        .await
        .unwrap()
        .expect("1ns ttl rounds up to 1ms");
    assert_eq!(
        sub_ms.extend(Duration::MAX).await,
        Err(RedisError::Rejected)
    );
    assert!(matches!(
        sub_ms.extend(max_i64_ms).await,
        Ok(true) | Err(RedisError::Rejected)
    ));
    assert!(sub_ms.extend(Duration::from_nanos(1)).await.unwrap());
    assert!(sub_ms.release().await.unwrap());

    for case in 0..128_u64 {
        let seed = 0x10c4_cafe_u64.wrapping_add(case.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut rng = Rng::new(seed);
        let duration = match rng.usize(5) {
            0 => Duration::ZERO,
            1 => Duration::from_nanos(rng.next_u64() % 1_000_000 + 1),
            2 => Duration::from_millis(rng.next_u64() % 60_000 + 1),
            3 => Duration::new(rng.next_u64(), (rng.next_u64() % 1_000_000_000) as u32),
            _ => Duration::MAX,
        };
        let key = format!("prop:{case}");
        match lock.try_acquire(&key, duration).await {
            Ok(Some(lease)) => {
                let ext = lease.extend(duration).await;
                assert_eq!(ext, Ok(true), "seed={seed}");
                assert!(lease.release().await.unwrap(), "seed={seed}");
            }
            Err(RedisError::Rejected) => {}
            other => panic!("unexpected result {other:?} for seed={seed} duration={duration:?}"),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn proptest_lock_lease_invariants_acquire_extend_release_takeover() {
    use crate::proptest_support::Rng;

    for case in 0..48_u64 {
        let seed = 0x5afe_1ea5_u64.wrapping_add(case.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut rng = Rng::new(seed);
        let lock = DistributedLock::in_memory();
        let mut holders: [Option<super::LockLease>; 3] = [None, None, None];
        let mut active_owner: Option<(String, tokio::time::Instant)> = None;

        for step in 0..32_u32 {
            let now = tokio::time::Instant::now();
            if active_owner
                .as_ref()
                .is_some_and(|(_, deadline)| *deadline <= now)
            {
                active_owner = None;
            }
            let slot = rng.usize(holders.len());
            match rng.usize(5) {
                0 => {
                    let ttl = Duration::from_millis(rng.range(5, 50) as u64);
                    let got = lock.try_acquire("shared", ttl).await.unwrap();
                    if active_owner.is_some() {
                        assert!(got.is_none(), "seed={seed} step={step}: mutual exclusion");
                    } else {
                        let lease = got.expect("free lock must be acquired");
                        active_owner = Some((lease.token().to_owned(), now + ttl));
                        holders[slot] = Some(lease);
                    }
                }
                1 => {
                    if let Some(lease) = holders[slot].as_ref() {
                        let ttl = Duration::from_millis(rng.range(5, 50) as u64);
                        let is_owner = active_owner
                            .as_ref()
                            .is_some_and(|(tok, _)| tok == lease.token());
                        let extended = lease.extend(ttl).await.unwrap();
                        assert_eq!(
                            extended, is_owner,
                            "seed={seed} step={step}: stale lease must not extend"
                        );
                        if extended {
                            active_owner = Some((lease.token().to_owned(), now + ttl));
                        }
                    }
                }
                2 => {
                    if let Some(lease) = holders[slot].take() {
                        let is_owner = active_owner
                            .as_ref()
                            .is_some_and(|(tok, _)| tok == lease.token());
                        let released = lease.release().await.unwrap();
                        assert_eq!(
                            released, is_owner,
                            "seed={seed} step={step}: stale lease must not release"
                        );
                        if released {
                            active_owner = None;
                        }
                    }
                }
                3 => {
                    if let Some(lease) = holders[slot].take() {
                        let is_owner = active_owner
                            .as_ref()
                            .is_some_and(|(tok, _)| tok == lease.token());
                        drop(lease);
                        if is_owner {
                            active_owner = None;
                        }
                    }
                }
                _ => {
                    let advance = Duration::from_millis(rng.range(1, 35) as u64);
                    tokio::time::advance(advance).await;
                }
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_tasks_never_violate_lock_mutual_exclusion() {
    let lock = DistributedLock::in_memory();
    let in_cs = Arc::new(AtomicUsize::new(0));
    let acquired_total = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let lock = lock.clone();
        let in_cs = in_cs.clone();
        let acquired_total = acquired_total.clone();
        handles.push(tokio::spawn(async move {
            for _ in 0..25 {
                if let Some(lease) = lock
                    .try_acquire("race", Duration::from_secs(5))
                    .await
                    .unwrap()
                {
                    let prev = in_cs.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(prev, 0, "two holders entered critical section");
                    acquired_total.fetch_add(1, Ordering::SeqCst);
                    assert!(lease.extend(Duration::from_secs(5)).await.unwrap());
                    tokio::task::yield_now().await;
                    assert_eq!(in_cs.fetch_sub(1, Ordering::SeqCst), 1);
                    assert!(lease.release().await.unwrap());
                } else {
                    tokio::task::yield_now().await;
                }
            }
        }));
    }
    for handle in handles {
        handle.await.unwrap();
    }
    assert!(acquired_total.load(Ordering::SeqCst) > 0);
}
