//! Redis 后端的 rollback、取消、drain 与 shutdown：单个进程的生命周期从不清共享 key，它们属于整个集群。

use super::{boot, harness, prefix, url};
use kxed_core::plugin::{
    Plugin, PluginDependencies, PluginDrain, PluginError, PluginFuture, PluginManager,
    PluginResult, PluginStart,
};
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugin_cache::{Cache, CachePlugin};
use kxed_plugin_redis::RedisPlugin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

    for _ in 0..2 {
        let (mut running, cache) = boot(harness(&prefix)).await;
        assert_eq!(
            cache.get("kept").await.unwrap().as_deref(),
            Some(&b"shared"[..])
        );
        running.shutdown().await.unwrap();
    }
}

/// 依赖方写入一条后 start 一直挂起，boot 被外部取消。
struct HangAfterCache;

impl Plugin for HangAfterCache {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<CachePlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let cache = ctx.require_state::<Cache>()?;
            cache.insert("cancelled", &b"shared"[..]).await.unwrap();
            std::future::pending().await
        })
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_cancelled_start_rolls_back_without_touching_shared_entries() {
    let prefix = prefix("cancel");
    let config = ConfigLoader::testing()
        .with_override("redis.url", url())
        .and_then(|loader| loader.with_override("cache.redis.prefix", prefix.as_str()))
        .and_then(|loader| loader.with_override("cache.redis.max_value_bytes", 64))
        .and_then(|loader| loader.load())
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.register(RedisPlugin::new()).unwrap();
    manager.register(CachePlugin::redis()).unwrap();
    manager.register(HangAfterCache).unwrap();
    let boot_result = tokio::time::timeout(Duration::from_secs(2), manager.boot()).await;
    assert!(
        boot_result.is_err(),
        "the hanging dependent never finishes start"
    );
    manager.shutdown().await.unwrap();

    let (mut running, cache) = boot(harness(&prefix)).await;
    assert_eq!(
        cache.get("cancelled").await.unwrap().as_deref(),
        Some(&b"shared"[..])
    );
    running.shutdown().await.unwrap();
}

/// 两轮 drain 期间读写 Redis 后端，记录是否一直可用。
struct DrainProbe(Arc<Mutex<Vec<&'static str>>>);

impl DrainProbe {
    async fn probe(&self, ctx: &PluginDrain, round: &'static str) -> PluginResult {
        let cache = ctx.require_state::<Cache>()?;
        cache.insert(round, &b"drain"[..]).await.unwrap();
        if cache.get(round).await.unwrap().is_some() {
            self.0.lock().unwrap().push(round);
        }
        Ok(())
    }
}

impl Plugin for DrainProbe {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<CachePlugin>();
    }

    fn begin_drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move { self.probe(&ctx, "begin_drain").await })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move { self.probe(&ctx, "drain").await })
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn the_shared_cache_stays_usable_through_both_drain_rounds() {
    let rounds = Arc::new(Mutex::new(Vec::new()));
    let (mut running, _) = boot(harness(&prefix("drain")).plugin(DrainProbe(rounds.clone()))).await;
    running.shutdown().await.unwrap();
    assert_eq!(*rounds.lock().unwrap(), ["begin_drain", "drain"]);
}
