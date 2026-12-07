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
