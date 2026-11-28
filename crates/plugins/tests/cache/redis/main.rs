//! 真实 Redis/Valkey 上的共享 cache：`cargo xtask services rounds --kv <redis|valkey> --only cache`。
//! 每个用例用自己的 `cache.redis.prefix`，不碰其他 key。

#![cfg(feature = "cache-redis")]

mod exclusive;
mod format;
mod lifecycle;
mod lock;
mod primitives;
#[cfg(unix)]
mod processes;
mod stale;
mod tags;

use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT, STORAGE_SETTLE};
use kxed_core::ProcessTopology;
use kxed_plugins::cache::{Cache, CacheError, CacheLocality, CachePlugin, CacheScope};
use kxed_plugins::redis::fred::prelude::{ClientLike, KeysInterface};
use kxed_plugins::redis::{RedisPlugin, RedisPool};
use std::sync::Arc;
use std::time::Duration;

fn url() -> String {
    std::env::var("KXED_TEST_CACHE_REDIS_URL")
        .expect("set KXED_TEST_CACHE_REDIS_URL to a dedicated Redis or Valkey")
}

fn prefix(name: &str) -> String {
    format!("test-{name}-{}", std::process::id())
}

fn harness(prefix: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("redis.url", url())
        .config_override("cache.backend", "redis")
        .config_override("cache.redis.prefix", prefix)
        .config_override("cache.redis.max_value_bytes", 64)
        .config_override("cache.redis.generation_refresh_interval", "200ms")
        .plugin(RedisPlugin::new())
        .plugin(CachePlugin::new())
}

async fn boot(harness: PluginHarness) -> (RunningPluginHarness, Arc<Cache>) {
    let running = harness.boot().await.unwrap();
    let cache = running.state::<Cache>().unwrap();
    (running, cache)
}

/// `cache.backend = "redis"`：两个进程各自的句柄读到彼此的写入与失效，集群里启动也不判降级。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_two_handles_share_values_and_invalidations() {
    let prefix = prefix("share");
    let (mut first, a) = boot(harness(&prefix).topology(ProcessTopology::cluster())).await;
    let (mut second, b) = boot(harness(&prefix).topology(ProcessTopology::cluster())).await;
    let scope = first.state::<CacheScope>().unwrap();
    assert_eq!(scope.locality(), CacheLocality::Shared);
    assert!(scope.is_clustered() && !scope.is_degraded());

    a.insert("user:1", &b"alice"[..]).await.unwrap();
    assert_eq!(
        b.get("user:1").await.unwrap().as_deref(),
        Some(&b"alice"[..])
    );
    a.insert("empty", &b""[..]).await.unwrap();
    assert_eq!(
        b.get("empty").await.unwrap().as_deref(),
        Some(&b""[..]),
        "an empty value is a hit, not a miss"
    );
    b.invalidate("user:1").await.unwrap();
    assert!(a.get("user:1").await.unwrap().is_none());

    a.insert("user:2", &b"bob"[..]).await.unwrap();
    b.get("user:2")
        .await
        .unwrap()
        .expect("b caches the current generation");
    a.invalidate_all().await.unwrap();
    assert!(
        a.get("user:2").await.unwrap().is_none(),
        "the invalidating process sees it at once"
    );
    until_async("other processes to see the new generation", async || {
        b.get("user:2").await.unwrap().is_none()
    })
    .await;

    assert_eq!(
        a.insert("big", vec![0_u8; 65]).await,
        Err(CacheError::ValueTooLarge)
    );
    a.insert("big", vec![0_u8; 64]).await.unwrap();
    assert!(b.get("big").await.unwrap().is_some());
    assert_eq!(
        a.insert("big", vec![0_u8; 65]).await,
        Err(CacheError::ValueTooLarge)
    );
    assert!(
        b.get("big").await.unwrap().is_none(),
        "an oversized write drops the previous value"
    );
    assert!(a.memory_usage().await.is_none());

    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// 新前缀的 generation 是 0，值 key 的格式见 README「Redis 后端」。
fn value_key(prefix: &str, key: &str) -> String {
    format!("kxed:cache:{prefix}:0:{key}")
}

/// 锁 key 不带 generation。
fn lock_key(prefix: &str, key: &str) -> String {
    format!("kxed:cache:{prefix}:lock:{key}")
}

async fn remaining_ms(pool: &RedisPool, key: &str) -> i64 {
    pool.pttl(key).await.unwrap()
}

async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(STORAGE_SETTLE, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not settle within STORAGE_SETTLE"));
}

/// 期限是服务端 PX：`time_to_live` 到期后读不到；`time_to_idle` 每次命中把剩余期限重置为空闲期限；两项并用时续期不越过写入时定下的绝对期限。到期用 `PEXPIRE` 立即触发，不按本机时钟等待。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn expiry_follows_time_to_live_or_time_to_idle() {
    let live = prefix("ttl");
    let (mut running, cache) =
        boot(harness(&live).config_override("cache.time_to_live", "1s")).await;
    let pool = running.state::<RedisPool>().unwrap();
    cache.insert("k", &b"v"[..]).await.unwrap();
    let ttl = remaining_ms(&pool, &value_key(&live, "k")).await;
    // -2 表示负载下 key 已经到期，-1 才说明写入没有带期限。
    assert!(
        ttl != -1 && ttl <= 1_000,
        "the write sets PX to time_to_live: {ttl}"
    );
    until_async("time_to_live expiry", async || {
        cache.get("k").await.unwrap().is_none()
    })
    .await;
    running.shutdown().await.unwrap();

    let idle = prefix("tti");
    let (mut running, cache) = boot(
        harness(&idle)
            .config_override("cache.time_to_live", serde_json::Value::Null)
            .config_override("cache.time_to_idle", "60s"),
    )
    .await;
    let pool = running.state::<RedisPool>().unwrap();
    let key = value_key(&idle, "k");
    cache.insert("k", &b"v"[..]).await.unwrap();
    let _: i64 = pool.pexpire(key.as_str(), 5_000, None).await.unwrap();
    assert!(remaining_ms(&pool, &key).await <= 5_000);
    assert!(cache.get("k").await.unwrap().is_some());
    let extended = remaining_ms(&pool, &key).await;
    assert!(
        extended > 30_000,
        "a hit resets the idle deadline to time_to_idle: {extended}"
    );
    let _: i64 = pool.pexpire(key.as_str(), 1, None).await.unwrap();
    // 用 EXISTS 观察，`get` 命中会再次续期。
    until_async("idle expiry", async || {
        let present: i64 = pool.exists(key.as_str()).await.unwrap();
        present == 0
    })
    .await;
    assert!(cache.get("k").await.unwrap().is_none());
    running.shutdown().await.unwrap();

    let both = prefix("ttl-tti");
    let (mut running, cache) = boot(
        harness(&both)
            .config_override("cache.time_to_live", "2s")
            .config_override("cache.time_to_idle", "60s"),
    )
    .await;
    let pool = running.state::<RedisPool>().unwrap();
    cache.insert("k", &b"v"[..]).await.unwrap();
    assert!(cache.get("k").await.unwrap().is_some());
    let clamped = remaining_ms(&pool, &value_key(&both, "k")).await;
    assert!(
        clamped != -1 && clamped <= 2_000,
        "hits never extend past time_to_live: {clamped}"
    );
    until_async("time_to_live expiry under hits", async || {
        cache.get("k").await.unwrap().is_none()
    })
    .await;
    running.shutdown().await.unwrap();
}

/// 共享 Redis 上不允许无界写入：选中 Redis 时两项期限都为 null 则 start 失败，不退回 Moka。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn redis_caches_need_an_expiry() {
    let error = harness(&prefix("expiry"))
        .config_override("cache.time_to_live", serde_json::Value::Null)
        .config_override("cache.time_to_idle", serde_json::Value::Null)
        .boot()
        .await
        .err()
        .expect("must fail closed")
        .to_string();
    assert!(error.contains("unbounded entries"), "{error}");
}

/// 断开后的命令在发出前就被拒绝，计数与条件写也是可重发的 `Unavailable`；读穿返回本次算出的值，不让读失败。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_lost_server_surfaces_as_unavailable() {
    let prefix = prefix("lost");
    let (mut running, cache) =
        boot(harness(&prefix).config_override("redis.command_timeout", "500ms")).await;
    let pool = running.state::<RedisPool>().unwrap();
    pool.quit().await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, cache.insert("k", &b"v"[..]))
        .await
        .expect("cache calls stay bounded");
    assert_eq!(outcome, Err(CacheError::Unavailable));
    let window = Duration::from_secs(60);
    assert_eq!(
        cache.increment("n", 1, window).await,
        Err(CacheError::Unavailable)
    );
    assert_eq!(
        cache.insert_if_absent("lease", &b"a"[..], window).await,
        Err(CacheError::Unavailable)
    );
    let computed = cache
        .get_or_compute("k", window, || async {
            Ok::<_, CacheError>(b"fresh".to_vec())
        })
        .await
        .expect("a cache outage does not fail the read");
    assert_eq!(&*computed, &b"fresh"[..]);
    let _ = running.shutdown().await;
}
