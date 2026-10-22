//! `get_or_compute_stale` 与 `touch` 在共享 Redis 上的行为：后台刷新全集群只有一份，touch 同时改头里的期限与服务端 PX。

use super::{boot, harness, prefix, remaining_ms, until_async, value_key};
use kxed_core::testing::UNTESTED_LEASE;
use kxed_plugin_cache::CacheError;
use kxed_plugin_redis::RedisPool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

async fn rates(calls: Arc<AtomicUsize>) -> Result<u64, CacheError> {
    tokio::time::sleep(Duration::from_millis(200)).await;
    Ok(calls.fetch_add(1, Ordering::SeqCst) as u64 + 1)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn two_processes_refresh_a_stale_value_only_once() {
    let prefix = prefix("stale");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let (fresh, stale) = (Duration::from_millis(100), UNTESTED_LEASE);
    let seeded = a
        .get_or_compute_stale("rates", fresh, stale, {
            let calls = calls.clone();
            move || rates(calls)
        })
        .await
        .unwrap();
    assert_eq!(seeded, 1);
    tokio::time::sleep(fresh * 2).await;

    let mut readers = Vec::new();
    for cache in [a.clone(), b.clone(), a.clone(), b.clone()] {
        let calls = calls.clone();
        readers.push(tokio::spawn(async move {
            cache
                .get_or_compute_stale("rates", fresh, stale, move || rates(calls))
                .await
                .unwrap()
        }));
    }
    for reader in readers {
        assert_eq!(reader.await.unwrap(), 1, "the stale value is served");
    }
    until_async("the background refresh to land", async || {
        let calls = calls.clone();
        a.get_or_compute_stale("rates", fresh, stale, move || rates(calls))
            .await
            .unwrap()
            == 2
    })
    .await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "one refresh across both processes"
    );
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn touch_rewrites_the_header_deadline_and_the_server_expiry() {
    let prefix = prefix("touch");
    let (mut running, cache) =
        boot(harness(&prefix).config_override("cache.time_to_live", "60s")).await;
    let pool = running.state::<RedisPool>().unwrap();
    cache.insert("k", &b"v"[..]).await.unwrap();
    assert!(cache.touch("k", Duration::from_secs(3_600)).await.unwrap());
    let ttl = remaining_ms(&pool, &value_key(&prefix, "k")).await;
    assert!(ttl > 60_000, "PX follows the new ttl: {ttl}");
    assert_eq!(cache.get("k").await.unwrap().as_deref(), Some(&b"v"[..]));

    assert!(!cache
        .touch("missing", Duration::from_secs(60))
        .await
        .unwrap());
    cache
        .increment("count", 1, Duration::from_secs(60))
        .await
        .unwrap();
    assert!(!cache.touch("count", Duration::from_secs(60)).await.unwrap());

    cache
        .insert_with_ttl("short", &b"v"[..], Duration::from_millis(50))
        .await
        .unwrap();
    until_async("the short entry to expire", async || {
        cache.get("short").await.unwrap().is_none()
    })
    .await;
    assert!(
        !cache.touch("short", Duration::from_secs(60)).await.unwrap(),
        "an expired value is not revived"
    );
    running.shutdown().await.unwrap();
}
