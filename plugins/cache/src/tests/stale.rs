use super::primitives::{cache_with, until};
use super::*;
use kxed_core::testing::EVENT_LIMIT;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Rates {
    version: usize,
}

async fn booted() -> (PluginManager, Arc<Cache>) {
    let mut manager = manager();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let cache = manager.app_state().require::<Cache>().unwrap();
    (manager, cache)
}

fn load(
    calls: &Arc<AtomicUsize>,
    delay: Duration,
) -> impl FnOnce() -> std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<Rates, CacheError>> + Send>,
> + Send
       + 'static {
    let calls = calls.clone();
    move || {
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            Ok(Rates {
                version: calls.fetch_add(1, Ordering::SeqCst) + 1,
            })
        })
    }
}

/// fresh 期内不重算；过了 fresh 的并发读取都拿旧值，后台只重算一次，之后读到新值。
#[tokio::test(flavor = "multi_thread")]
async fn stale_reads_return_the_old_value_and_refresh_once_in_the_background() {
    let (mut manager, cache) = booted().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let (fresh, stale) = (Duration::from_millis(100), Duration::from_secs(30));
    let first = cache
        .get_or_compute_stale("rates", fresh, stale, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(first, Rates { version: 1 });
    let within = cache
        .get_or_compute_stale("rates", fresh, stale, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(
        (within, calls.load(Ordering::SeqCst)),
        (Rates { version: 1 }, 1)
    );

    tokio::time::sleep(fresh * 2).await;
    let readers: Vec<_> = (0..8)
        .map(|_| {
            let (cache, calls) = (cache.clone(), calls.clone());
            tokio::spawn(async move {
                cache
                    .get_or_compute_stale(
                        "rates",
                        fresh,
                        stale,
                        load(&calls, Duration::from_millis(200)),
                    )
                    .await
                    .unwrap()
            })
        })
        .collect();
    for reader in readers {
        assert_eq!(
            reader.await.unwrap(),
            Rates { version: 1 },
            "the stale value is served"
        );
    }
    until("the background refresh to land", async || {
        cache
            .get_or_compute_stale("rates", fresh, stale, load(&calls, Duration::ZERO))
            .await
            .unwrap()
            == Rates { version: 2 }
    })
    .await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "one refresh, no extra computes"
    );
    manager.shutdown().await.unwrap();
}

/// 超过 stale 后条目已不在，同步重算。
#[tokio::test]
async fn a_read_past_the_stale_window_recomputes_synchronously() {
    let (mut manager, cache) = booted().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let (fresh, stale) = (Duration::from_millis(30), Duration::from_millis(100));
    cache
        .get_or_compute_stale("rates", fresh, stale, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    until("the stale window to end", async || {
        cache.get("rates").await.unwrap().is_none()
    })
    .await;
    let value = cache
        .get_or_compute_stale("rates", fresh, stale, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(value, Rates { version: 2 });
    manager.shutdown().await.unwrap();
}

/// 后台刷新失败时继续返回旧值并释放刷新锁，下一次读取再试。
#[tokio::test]
async fn a_failed_refresh_keeps_serving_the_old_value_and_retries() {
    let (mut manager, cache) = booted().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let (fresh, stale) = (Duration::from_millis(30), Duration::from_secs(30));
    cache
        .get_or_compute_stale("rates", fresh, stale, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    tokio::time::sleep(fresh * 3).await;
    let failing = || async { Err::<Rates, _>(CacheError::Unavailable) };
    let served = cache
        .get_or_compute_stale("rates", fresh, stale, failing)
        .await
        .unwrap();
    assert_eq!(served, Rates { version: 1 });
    until(
        "the lock of the failed refresh to be released",
        async || {
            let lock = cache.try_lock("stale:rates", EVENT_LIMIT).await.unwrap();
            lock.is_some()
        },
    )
    .await;
    until("the retry to refresh the value", async || {
        cache
            .get_or_compute_stale("rates", fresh, stale, load(&calls, Duration::ZERO))
            .await
            .unwrap()
            == Rates { version: 2 }
    })
    .await;
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn touch_extends_a_live_value_and_ignores_missing_keys_and_counters() {
    let cache = cache_with(&[]);
    cache
        .insert_with_ttl("k", &b"v"[..], Duration::from_millis(200))
        .await
        .unwrap();
    assert!(cache.touch("k", Duration::from_secs(3_600)).await.unwrap());
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(cache.get("k").await.unwrap().as_deref(), Some(&b"v"[..]));

    assert!(!cache
        .touch("missing", Duration::from_secs(60))
        .await
        .unwrap());
    cache
        .increment("count", 1, Duration::from_secs(60))
        .await
        .unwrap();
    assert!(!cache
        .touch("count", Duration::from_secs(3_600))
        .await
        .unwrap());

    cache
        .insert_with_ttl("short", &b"v"[..], Duration::from_millis(100))
        .await
        .unwrap();
    assert!(cache
        .touch("short", Duration::from_millis(50))
        .await
        .unwrap());
    until("the shortened entry to expire", async || {
        cache.get("short").await.unwrap().is_none()
    })
    .await;
}
