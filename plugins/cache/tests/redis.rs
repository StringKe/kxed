//! 真实 Redis/Valkey 上的共享 cache：`cargo xtask services rounds --kv <redis|valkey> --only cache`。
//! 每个用例用自己的 `cache.redis.prefix`，不碰其他 key。

#![cfg(feature = "redis")]

use kxed_core::plugin::{Plugin, PluginDependencies, PluginError, PluginFuture, PluginStart};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::ProcessTopology;
use kxed_plugin_cache::{Cache, CacheError, CacheLocality, CachePlugin, CacheScope};
use kxed_plugin_redis::fred::prelude::ClientLike;
use kxed_plugin_redis::{RedisPlugin, RedisPool};
use std::sync::{Arc, Mutex};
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
        .config_override("cache.redis.prefix", prefix)
        .config_override("cache.redis.max_value_bytes", 64)
        .config_override("cache.redis.generation_refresh", "200ms")
        .plugin(RedisPlugin::new())
        .plugin(CachePlugin::redis())
}

async fn boot(harness: PluginHarness) -> (RunningPluginHarness, Arc<Cache>) {
    let running = harness.boot().await.unwrap();
    let cache = running.state::<Cache>().unwrap();
    (running, cache)
}

#[tokio::test]
async fn redis_caches_require_the_shared_redis_plugin() {
    let error = PluginHarness::new()
        .plugin(CachePlugin::redis())
        .boot()
        .await
        .err()
        .expect("missing Redis capability must fail")
        .to_string();
    assert!(error.contains("RedisCapability"), "{error}");
}

/// 两个进程各自的句柄读到彼此的写入与失效；集群里启动也不判降级。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn two_handles_share_values_and_invalidations() {
    let prefix = prefix("share");
    let (mut first, a) = boot(harness(&prefix).topology(ProcessTopology::cluster())).await;
    let (mut second, b) = boot(harness(&prefix).topology(ProcessTopology::cluster())).await;
    let scope = first.state::<CacheScope>().unwrap();
    assert_eq!(scope.locality(), CacheLocality::Shared);
    assert!(scope.clustered() && !scope.is_degraded());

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
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(
        b.get("user:2").await.unwrap().is_none(),
        "other processes see it within generation_refresh"
    );

    assert_eq!(
        a.insert("big", vec![0_u8; 65]).await,
        Err(CacheError::ValueTooLarge)
    );
    a.insert("big", vec![0_u8; 64]).await.unwrap();
    assert_eq!(
        a.insert("big", vec![0_u8; 65]).await,
        Err(CacheError::ValueTooLarge)
    );
    assert!(
        b.get("big").await.unwrap().is_none(),
        "an oversized write drops the previous value"
    );
    assert!(a.local_usage().await.is_none());

    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// `time_to_live` 到期后读不到；`time_to_idle` 每次命中续期；两项并用时续期不越过绝对期限。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn expiry_follows_time_to_live_or_time_to_idle() {
    let live = prefix("ttl");
    let (mut running, cache) =
        boot(harness(&live).config_override("cache.time_to_live", "1s")).await;
    cache.insert("k", &b"v"[..]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert!(cache.get("k").await.unwrap().is_none());
    running.shutdown().await.unwrap();

    let idle = prefix("tti");
    let (mut running, cache) = boot(
        harness(&idle)
            .config_override("cache.time_to_live", serde_json::Value::Null)
            .config_override("cache.time_to_idle", "1s"),
    )
    .await;
    cache.insert("k", &b"v"[..]).await.unwrap();
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(
            cache.get("k").await.unwrap().is_some(),
            "each hit extends the idle deadline"
        );
    }
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert!(cache.get("k").await.unwrap().is_none());
    running.shutdown().await.unwrap();

    // 两项都有：空闲续期不越过写入时定下的绝对期限。
    let both = prefix("ttl-tti");
    let (mut running, cache) = boot(
        harness(&both)
            .config_override("cache.time_to_live", "2s")
            .config_override("cache.time_to_idle", "1s"),
    )
    .await;
    cache.insert("k", &b"v"[..]).await.unwrap();
    for _ in 0..2 {
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert!(cache.get("k").await.unwrap().is_some());
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        cache.get("k").await.unwrap().is_none(),
        "hits never extend past time_to_live"
    );
    running.shutdown().await.unwrap();
}

/// 共享 Redis 上不允许无界写入：两项期限都为 null 时 start 失败。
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

struct FailAfterCache(Arc<Mutex<Option<Cache>>>);

impl Plugin for FailAfterCache {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<CachePlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let cache = ctx.require_state::<Cache>()?;
            cache.insert("kept", &b"shared"[..]).await.unwrap();
            *self.0.lock().unwrap() = Some(cache.as_ref().clone());
            Err(PluginError::message("dependent startup failed"))
        })
    }
}

/// 单个进程的启动回滚与正常退出都不清共享 key：它们属于整个集群。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn rollback_and_shutdown_leave_shared_entries_in_place() {
    let prefix = prefix("rollback");
    let observed = Arc::new(Mutex::new(None));
    assert!(harness(&prefix)
        .plugin(FailAfterCache(observed.clone()))
        .boot()
        .await
        .is_err());
    assert!(observed.lock().unwrap().is_some());

    let (mut running, cache) = boot(harness(&prefix)).await;
    assert_eq!(
        cache.get("kept").await.unwrap().as_deref(),
        Some(&b"shared"[..])
    );
    running.shutdown().await.unwrap();

    let (mut again, cache) = boot(harness(&prefix)).await;
    assert_eq!(
        cache.get("kept").await.unwrap().as_deref(),
        Some(&b"shared"[..])
    );
    again.shutdown().await.unwrap();
}

/// 服务端不可达时返回 `Unavailable`，不 panic、不挂住调用方。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_lost_server_surfaces_as_unavailable() {
    let prefix = prefix("lost");
    let (mut running, cache) =
        boot(harness(&prefix).config_override("redis.command_timeout", "500ms")).await;
    let pool = running.state::<RedisPool>().unwrap();
    pool.quit().await.unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), cache.insert("k", &b"v"[..]))
        .await
        .expect("cache calls stay bounded");
    assert_eq!(outcome, Err(CacheError::Unavailable));
    let _ = running.shutdown().await;
}
