use super::*;
use std::time::Duration;

async fn memory_cache() -> (PluginManager, Cache) {
    let mut manager = manager();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let cache = manager
        .app_state()
        .require::<Cache>()
        .unwrap()
        .as_ref()
        .clone();
    (manager, cache)
}

#[tokio::test]
async fn cooldown_acquires_once_blocks_within_window_and_clears() {
    let (mut manager, cache) = memory_cache().await;
    let deduper = cache.cooldown().with_namespace("alerts");
    assert_eq!(deduper.key_prefix(), "alerts:cooldown");

    assert!(
        deduper
            .try_acquire("disk-full", Duration::from_secs(60))
            .await
            .unwrap()
    );
    assert!(
        !deduper
            .try_acquire("disk-full", Duration::from_secs(60))
            .await
            .unwrap()
    );

    let rem = deduper.remaining("disk-full").await.unwrap().unwrap();
    assert!(rem > Duration::ZERO && rem <= Duration::from_secs(60));

    deduper.clear("disk-full").await.unwrap();
    assert!(deduper.remaining("disk-full").await.unwrap().is_none());
    assert!(
        deduper
            .try_acquire("disk-full", Duration::from_secs(60))
            .await
            .unwrap()
    );

    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn cooldown_isolates_namespaces_and_allows_reacquire_after_expiry() {
    let (mut manager, cache) = memory_cache().await;
    let a = CooldownDeduper::new(cache.clone()).with_namespace("svc-a");
    let b = CooldownDeduper::new(cache.clone()).with_namespace("svc-b");

    assert!(a.try_acquire("k", Duration::from_millis(40)).await.unwrap());
    assert!(b.try_acquire("k", Duration::from_millis(40)).await.unwrap());
    assert!(!a.try_acquire("k", Duration::from_millis(40)).await.unwrap());

    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(a.remaining("k").await.unwrap().is_none());
    assert!(a.try_acquire("k", Duration::from_millis(40)).await.unwrap());

    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn cooldown_rejects_empty_key_and_zero_duration() {
    let (mut manager, cache) = memory_cache().await;
    assert_eq!(
        cache.try_cooldown("", Duration::from_secs(5)).await,
        Err(CacheError::InvalidArgument)
    );
    assert_eq!(
        cache.try_cooldown("k", Duration::ZERO).await,
        Err(CacheError::InvalidArgument)
    );
    assert_eq!(
        cache.cooldown_remaining("").await,
        Err(CacheError::InvalidArgument)
    );
    assert_eq!(
        cache.clear_cooldown("").await,
        Err(CacheError::InvalidArgument)
    );
    manager.shutdown().await.unwrap();
}
