use super::primitives::{cache_with, until};
use super::*;
use kxed_core::testing::UNTESTED_LEASE as HOUR;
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

/// 等到 key 的刷新锁可取，说明本次后台刷新已写入并释放。
async fn refresh_settled(cache: &Cache, key: &str) {
    until("the background refresh to finish", async || {
        match cache.try_lock(format!("stale:{key}"), HOUR).await.unwrap() {
            Some(lock) => lock.release().await.unwrap(),
            None => false,
        }
    })
    .await;
}

async fn stored_version(cache: &Cache, key: &str) -> Rates {
    let bytes = cache.get(key).await.unwrap().unwrap();
    serde_json::from_slice(&bytes[8..]).unwrap()
}

/// fresh 内不重算；fresh 为零时每次读取都是旧值，并发读取只触发一次后台重算。
#[tokio::test(flavor = "multi_thread")]
async fn stale_reads_return_the_old_value_and_refresh_once_in_the_background() {
    let (mut manager, cache) = booted().await;
    let calls = Arc::new(AtomicUsize::new(0));
    for _ in 0..2 {
        let value = cache
            .get_or_compute_stale("within", HOUR, HOUR, load(&calls, Duration::ZERO))
            .await
            .unwrap();
        assert_eq!(value, Rates { version: 1 });
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1, "no recompute within fresh");

    let calls = Arc::new(AtomicUsize::new(0));
    let first = cache
        .get_or_compute_stale("rates", Duration::ZERO, HOUR, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(first, Rates { version: 1 });
    let readers: Vec<_> = (0..8)
        .map(|_| {
            let (cache, calls) = (cache.clone(), calls.clone());
            tokio::spawn(async move {
                let slow = load(&calls, Duration::from_millis(100));
                cache
                    .get_or_compute_stale("rates", Duration::ZERO, HOUR, slow)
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
    refresh_settled(&cache, "rates").await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "one refresh, no extra computes"
    );
    assert_eq!(stored_version(&cache, "rates").await, Rates { version: 2 });
    manager.shutdown().await.unwrap();
}

/// 超过 stale 后条目已不在，同步重算。
#[tokio::test]
async fn a_read_past_the_stale_window_recomputes_synchronously() {
    let (mut manager, cache) = booted().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let stale = Duration::from_millis(50);
    cache
        .get_or_compute_stale("rates", Duration::ZERO, stale, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    until("the stale window to end", async || {
        cache.get("rates").await.unwrap().is_none()
    })
    .await;
    let value = cache
        .get_or_compute_stale("rates", Duration::ZERO, stale, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(value, Rates { version: 2 });
    manager.shutdown().await.unwrap();
}

/// 后台刷新失败或 compute panic 时继续返回旧值、释放刷新锁、plugin 保持健康，下一次读取再试。
#[tokio::test]
async fn a_failed_or_panicking_refresh_keeps_serving_the_old_value_and_retries() {
    let (mut manager, cache) = booted().await;
    let calls = Arc::new(AtomicUsize::new(0));
    cache
        .get_or_compute_stale("rates", Duration::ZERO, HOUR, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    let failing = || async { Err::<Rates, _>(CacheError::Unavailable) };
    let panicking = || async { panic!("compute blew up") };
    let served = cache
        .get_or_compute_stale("rates", Duration::ZERO, HOUR, failing)
        .await
        .unwrap();
    assert_eq!(served, Rates { version: 1 });
    refresh_settled(&cache, "rates").await;
    let served = cache
        .get_or_compute_stale::<Rates, CacheError, _, _>("rates", Duration::ZERO, HOUR, panicking)
        .await
        .unwrap();
    assert_eq!(served, Rates { version: 1 });
    refresh_settled(&cache, "rates").await;
    cache
        .get_or_compute_stale("rates", Duration::ZERO, HOUR, load(&calls, Duration::ZERO))
        .await
        .unwrap();
    refresh_settled(&cache, "rates").await;
    assert_eq!(stored_version(&cache, "rates").await, Rates { version: 2 });
    manager
        .shutdown()
        .await
        .expect("a panicking refresh leaves the plugin healthy");
}

/// 同期限的旁证 key 到期时，被 touch 的 key 仍在。
#[tokio::test]
async fn touch_extends_a_live_value_and_ignores_missing_keys_and_counters() {
    let cache = cache_with(&[]);
    let short = Duration::from_millis(100);
    for key in ["k", "witness"] {
        cache.insert_with_ttl(key, &b"v"[..], short).await.unwrap();
    }
    assert!(cache.touch("k", HOUR).await.unwrap());
    until("the untouched witness to expire", async || {
        cache.get("witness").await.unwrap().is_none()
    })
    .await;
    assert_eq!(cache.get("k").await.unwrap().as_deref(), Some(&b"v"[..]));

    assert!(!cache.touch("missing", HOUR).await.unwrap());
    cache.increment("count", 1, HOUR).await.unwrap();
    assert!(!cache.touch("count", HOUR).await.unwrap());

    cache
        .insert_with_ttl("shortened", &b"v"[..], HOUR)
        .await
        .unwrap();
    assert!(
        cache
            .touch("shortened", Duration::from_millis(50))
            .await
            .unwrap()
    );
    until("the shortened entry to expire", async || {
        cache.get("shortened").await.unwrap().is_none()
    })
    .await;
}
