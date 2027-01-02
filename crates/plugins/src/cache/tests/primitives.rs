use super::limits::handle;
use super::*;
use kxed_core::testing::EVENT_LIMIT;
use std::time::Duration;

pub(super) fn cache_with(overrides: &[(&str, &str)]) -> Cache {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    let config = loader.load().unwrap().config::<CacheConfig>().unwrap();
    handle(&config)
}

pub(super) async fn until(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not happen within EVENT_LIMIT"));
}

/// 持有者等于旧值才覆盖：第一次要求 key 不存在，之后只有旧值相同才写入。
#[tokio::test]
async fn compare_and_swap_writes_only_when_the_value_matches() {
    let cache = cache_with(&[]);
    let ttl = Duration::from_secs(30);
    assert!(
        cache
            .compare_and_swap("lease", None, &b"a"[..], ttl)
            .await
            .unwrap()
    );
    assert!(
        !cache
            .compare_and_swap("lease", None, &b"b"[..], ttl)
            .await
            .unwrap()
    );
    assert_eq!(&*cache.get("lease").await.unwrap().unwrap(), b"a");
    assert!(
        !cache
            .compare_and_swap("lease", Some(b"b"), &b"c"[..], ttl)
            .await
            .unwrap()
    );
    assert!(
        cache
            .compare_and_swap("lease", Some(b"a"), &b"b"[..], ttl)
            .await
            .unwrap()
    );
    assert_eq!(&*cache.get("lease").await.unwrap().unwrap(), b"b");
}

/// 计数不算值：要求不存在时可以覆盖它。
#[tokio::test]
async fn compare_and_swap_treats_a_counter_as_absent() {
    let cache = cache_with(&[]);
    cache
        .increment("count", 3, Duration::from_secs(30))
        .await
        .unwrap();
    assert!(
        cache
            .compare_and_swap("count", None, &b"v"[..], Duration::from_secs(30))
            .await
            .unwrap()
    );
    assert_eq!(&*cache.get("count").await.unwrap().unwrap(), b"v");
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
    assert!(
        cache
            .insert_if_absent("lock", &b"a"[..], lease)
            .await
            .unwrap()
    );
    assert!(
        !cache
            .insert_if_absent("lock", &b"b"[..], lease)
            .await
            .unwrap()
    );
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

/// 处理中标记被后来者换掉之后，按旧值的比较删除不动新值。
#[tokio::test]
async fn remove_if_equal_leaves_a_value_that_was_replaced() {
    let cache = cache_with(&[]);
    cache.insert("marker", &b"processing:1"[..]).await.unwrap();
    cache.insert("marker", &b"processing:2"[..]).await.unwrap();
    assert!(
        !cache
            .remove_if_equal("marker", "processing:1")
            .await
            .unwrap()
    );
    let kept = cache.get("marker").await.unwrap();
    assert_eq!(kept.as_deref(), Some(&b"processing:2"[..]));
    assert!(
        cache
            .remove_if_equal("marker", "processing:2")
            .await
            .unwrap()
    );
    assert!(cache.get("marker").await.unwrap().is_none());
    assert!(
        !cache
            .remove_if_equal("marker", "processing:2")
            .await
            .unwrap()
    );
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
async fn debug_trace_records_get_set_and_invalidate_only_inside_active_scope() {
    use kxed_core::debug_trace::{DebugTraceLimits, DebugTraceSession, TraceThresholds, scope};
    use std::sync::Arc;

    let cache = cache_with(&[]);
    assert!(cache.get("outside").await.unwrap().is_none());
    cache.insert("outside", &b"v0"[..]).await.unwrap();
    cache.invalidate("outside").await.unwrap();

    let session = Arc::new(DebugTraceSession::new(
        "trace-cache".into(),
        "dev".into(),
        "/_debug_bar".into(),
        "en".into(),
        "GET".into(),
        "/cache".into(),
        "req-cache".into(),
        DebugTraceLimits::default(),
        TraceThresholds::default(),
    ));
    Box::pin(scope(Arc::clone(&session), async {
        assert!(cache.get("k1").await.unwrap().is_none());
        cache.insert("k1", &b"v1"[..]).await.unwrap();
        assert_eq!(cache.get("k1").await.unwrap().as_deref(), Some(&b"v1"[..]));
        cache.invalidate("k1").await.unwrap();
    }))
    .await;

    let snap = session.snapshot();
    let entries = snap.panels.get("cache").expect("cache trace entries");
    let ops: Vec<&str> = entries
        .iter()
        .map(|entry| entry.event_type.as_ref())
        .collect();
    assert_eq!(
        ops,
        vec!["cache.get", "cache.set", "cache.get", "cache.invalidate"]
    );
    let hits: Vec<Option<&str>> = entries
        .iter()
        .map(|entry| entry.fields.get("hit").and_then(|v| v.as_str()))
        .collect();
    assert_eq!(
        hits,
        vec![Some("miss"), Some("ok"), Some("hit"), Some("ok")]
    );
}
