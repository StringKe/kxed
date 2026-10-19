use super::limits::handle;
use super::*;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn cache_with(overrides: &[(&str, &str)]) -> Cache {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    let config = loader.load().unwrap().config::<CacheConfig>().unwrap();
    handle(&config)
}

async fn until(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not happen within EVENT_LIMIT"));
}

/// 逐 key 期限替代 `cache.time_to_live`：配置 1s 的条目到期时，写成 1h 的条目仍可读。
#[tokio::test]
async fn a_per_key_ttl_replaces_the_configured_time_to_live() {
    let cache = cache_with(&[("cache.time_to_live", "1s")]);
    cache.insert("default", &b"v"[..]).await.unwrap();
    cache
        .insert_with_ttl("long", &b"v"[..], Duration::from_secs(3_600))
        .await
        .unwrap();
    cache
        .insert_with_ttl("short", &b"v"[..], Duration::from_millis(50))
        .await
        .unwrap();
    until("the 50ms entry to expire", async || {
        cache.get("short").await.unwrap().is_none()
    })
    .await;
    until("the configured 1s entry to expire", async || {
        cache.get("default").await.unwrap().is_none()
    })
    .await;
    assert!(cache.get("long").await.unwrap().is_some());
}

/// `time_to_idle` 的续期不越过逐 key 的绝对期限：持续命中也会到期。
#[tokio::test]
async fn idle_renewal_never_extends_past_a_per_key_ttl() {
    let cache = cache_with(&[
        ("cache.time_to_live", "365days"),
        ("cache.time_to_idle", "60s"),
    ]);
    cache
        .insert_with_ttl("k", &b"v"[..], Duration::from_millis(200))
        .await
        .unwrap();
    until("the entry to expire under constant reads", async || {
        cache.get("k").await.unwrap().is_none()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_if_absent_admits_exactly_one_writer_until_the_lease_ends() {
    let cache = cache_with(&[]);
    let lease = Duration::from_millis(100);
    assert!(cache
        .insert_if_absent("lock", &b"a"[..], lease)
        .await
        .unwrap());
    assert!(!cache
        .insert_if_absent("lock", &b"b"[..], lease)
        .await
        .unwrap());
    assert_eq!(cache.get("lock").await.unwrap().as_deref(), Some(&b"a"[..]));
    until("the lease to expire", async || {
        cache
            .insert_if_absent("lock", &b"c"[..], lease)
            .await
            .unwrap()
    })
    .await;
    assert_eq!(cache.get("lock").await.unwrap().as_deref(), Some(&b"c"[..]));

    let writers = (0..16_u8).map(|index| {
        let cache = cache.clone();
        tokio::spawn(async move {
            cache
                .insert_if_absent("race", vec![index], Duration::from_secs(60))
                .await
                .unwrap()
        })
    });
    let mut winners = 0;
    for writer in writers.collect::<Vec<_>>() {
        winners += usize::from(writer.await.unwrap());
    }
    assert_eq!(winners, 1);
}

/// 同一 owner 再占一次仍算占到（`Indeterminate` 之后的读回走同一路径），别的 owner 在期限内占不到，到期后可以接手。
#[tokio::test(flavor = "multi_thread")]
async fn acquire_reads_back_the_owner_and_admits_one_owner_until_the_lease_ends() {
    let cache = cache_with(&[]);
    let lease = Duration::from_millis(100);
    assert!(cache.acquire("job", "run-a", lease).await.unwrap());
    assert!(
        cache.acquire("job", "run-a", lease).await.unwrap(),
        "the owner that wrote the key holds it"
    );
    assert!(!cache.acquire("job", "run-b", lease).await.unwrap());
    until("the lease to expire", async || {
        cache.acquire("job", "run-b", lease).await.unwrap()
    })
    .await;
    assert!(!cache.acquire("job", "run-a", lease).await.unwrap());
}

/// 处理中标记被后来者换掉之后，按旧值的比较删除不动新值。
#[tokio::test]
async fn remove_if_equal_leaves_a_value_that_was_replaced() {
    let cache = cache_with(&[]);
    cache.insert("marker", &b"processing:1"[..]).await.unwrap();
    cache.insert("marker", &b"processing:2"[..]).await.unwrap();
    assert!(!cache
        .remove_if_equal("marker", "processing:1")
        .await
        .unwrap());
    let kept = cache.get("marker").await.unwrap();
    assert_eq!(kept.as_deref(), Some(&b"processing:2"[..]));
    assert!(cache
        .remove_if_equal("marker", "processing:2")
        .await
        .unwrap());
    assert!(cache.get("marker").await.unwrap().is_none());
    assert!(!cache
        .remove_if_equal("marker", "processing:2")
        .await
        .unwrap());
}

#[tokio::test]
async fn an_oversized_conditional_write_leaves_the_current_value() {
    let cache = handle(
        &ConfigLoader::testing()
            .with_override("cache.max_capacity_bytes", 8)
            .unwrap()
            .with_override("cache.max_entries", 1)
            .unwrap()
            .load()
            .unwrap()
            .config::<CacheConfig>()
            .unwrap(),
    );
    cache.insert("k", &b"v"[..]).await.unwrap();
    let ttl = Duration::from_secs(60);
    assert_eq!(
        cache.insert_if_absent("k", vec![0_u8; 8], ttl).await,
        Err(CacheError::ValueTooLarge)
    );
    assert_eq!(cache.get("k").await.unwrap().as_deref(), Some(&b"v"[..]));
}

#[tokio::test(flavor = "multi_thread")]
async fn increments_are_atomic_and_counters_are_not_cache_values() {
    let cache = cache_with(&[]);
    let window = Duration::from_secs(60);
    assert_eq!(cache.increment("hits", 5, window).await, Ok(5));
    assert_eq!(cache.increment("hits", -2, window).await, Ok(3));
    let adders = (0..64).map(|_| {
        let cache = cache.clone();
        tokio::spawn(async move { cache.increment("hits", 1, window).await.unwrap() })
    });
    for adder in adders.collect::<Vec<_>>() {
        adder.await.unwrap();
    }
    assert_eq!(cache.increment("hits", 0, window).await, Ok(67));
    assert!(cache.get("hits").await.unwrap().is_none());

    cache.insert("value", &b"7"[..]).await.unwrap();
    assert_eq!(
        cache.increment("value", 1, window).await,
        Err(CacheError::NotACounter)
    );
    assert_eq!(cache.increment("max", i64::MAX, window).await, Ok(i64::MAX));
    assert_eq!(
        cache.increment("max", 1, window).await,
        Err(CacheError::NotACounter)
    );
    assert_eq!(cache.increment("max", 0, window).await, Ok(i64::MAX));

    cache.insert("hits", &b"reset"[..]).await.unwrap();
    assert_eq!(
        cache.get("hits").await.unwrap().as_deref(),
        Some(&b"reset"[..])
    );
}

/// 计数的期限在创建时定下，之后的累加不续期：持续累加的窗口照样结束并从头计数。
#[tokio::test]
async fn a_counter_window_ends_even_while_it_keeps_counting() {
    let cache = cache_with(&[("cache.time_to_idle", "60s")]);
    let window = Duration::from_millis(200);
    assert_eq!(cache.increment("window", 1, window).await, Ok(1));
    until("the counter window to restart", async || {
        cache.increment("window", 1, window).await.unwrap() == 1
    })
    .await;
}

#[tokio::test]
async fn get_or_compute_caches_successes_only() {
    let cache = cache_with(&[]);
    let calls = &AtomicUsize::new(0);
    let ttl = Duration::from_secs(60);
    let compute = move || async move {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, CacheError>(b"fresh".to_vec())
    };
    let first = cache.get_or_compute("k", ttl, compute).await.unwrap();
    let second = cache.get_or_compute("k", ttl, compute).await.unwrap();
    assert_eq!((&*first, &*second), (&b"fresh"[..], &b"fresh"[..]));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let failed = cache
        .get_or_compute("e", ttl, || async {
            Err::<Vec<u8>, _>(CacheError::Unavailable)
        })
        .await;
    assert_eq!(failed, Err(CacheError::Unavailable));
    assert!(cache.get("e").await.unwrap().is_none());
}

#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Plan {
    name: String,
    seats: u32,
}

/// JSON 版本返回类型化的值：第二次读命中不再计算；存着结构改过前的旧字节时按未命中计算并覆盖。
#[tokio::test]
async fn get_or_compute_json_decodes_hits_and_replaces_undecodable_values() {
    let cache = cache_with(&[]);
    let calls = &AtomicUsize::new(0);
    let ttl = Duration::from_secs(60);
    let compute = move || async move {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, CacheError>(Plan {
            name: "team".to_owned(),
            seats: 5,
        })
    };
    let first = cache
        .get_or_compute_json("plan", ttl, compute)
        .await
        .unwrap();
    let second: Plan = cache
        .get_or_compute_json("plan", ttl, compute)
        .await
        .unwrap();
    assert_eq!((first.seats, &second), (5, &first));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    cache.insert("old", &b"{\"title\":1}"[..]).await.unwrap();
    let replaced: Plan = cache
        .get_or_compute_json("old", ttl, compute)
        .await
        .unwrap();
    assert_eq!(replaced, first);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let stored = cache.get("old").await.unwrap().unwrap();
    assert_eq!(serde_json::from_slice::<Plan>(&stored).unwrap(), first);
}

/// key 超限是确定结论，读穿不把它当成后端故障吞掉，也不调用 `compute`。
#[tokio::test]
async fn get_or_compute_still_rejects_an_oversized_key() {
    let cache = cache_with(&[]);
    let calls = &AtomicUsize::new(0);
    let key = "k".repeat(MAX_KEY_BYTES + 1);
    let outcome = cache
        .get_or_compute(key, Duration::from_secs(60), move || async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, CacheError>(Vec::<u8>::new())
        })
        .await;
    assert_eq!(outcome, Err(CacheError::KeyTooLarge));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// 并发未命中各自计算，但全部调用方拿到先写入者的值。
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_misses_all_return_the_first_written_value() {
    let cache = cache_with(&[]);
    let callers = (0..8_u8).map(|index| {
        let cache = cache.clone();
        tokio::spawn(async move {
            cache
                .get_or_compute("shared", Duration::from_secs(60), move || async move {
                    tokio::task::yield_now().await;
                    Ok::<_, CacheError>(vec![index])
                })
                .await
                .unwrap()
        })
    });
    let mut seen = Vec::new();
    for caller in callers.collect::<Vec<_>>() {
        seen.push(caller.await.unwrap());
    }
    let stored = cache.get("shared").await.unwrap().unwrap();
    assert!(seen.iter().all(|value| *value == stored), "{seen:?}");
}
