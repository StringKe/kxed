use super::*;
use crate::cache::handle::Backend;
use crate::cache::local::{Entry, LocalCache};
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun, PluginStop,
};
use kxed_core::{ConfigLoader, ProcessTopology};
use std::sync::Mutex;

mod backend;
mod command_warning;
mod compute;
mod config;
mod cooldown;
mod exclusive;
#[cfg(all(feature = "cache-sql", feature = "seaorm-sqlite"))]
mod governance;
mod limits;
mod lock;
mod lock_table;
mod primitives;
mod scope;
mod sorted;
#[cfg(all(feature = "cache-sql", feature = "seaorm-sqlite"))]
mod sql;
#[cfg(all(feature = "cache-sql", feature = "seaorm-sqlite"))]
mod sql_integration;
mod stale;
mod tags;

fn local(cache: &Cache) -> Arc<LocalCache> {
    match cache.backend() {
        Backend::Local(local) => local.cache.clone(),
        #[cfg(feature = "cache-redis")]
        Backend::Redis(_) => panic!("expected the local backend"),
        #[cfg(feature = "cache-sql")]
        Backend::Sql(_) => panic!("expected the local backend"),
        Backend::Custom(_) => panic!("expected the local backend"),
    }
}

fn manager() -> PluginManager {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager
}

struct FailAfterCache(Arc<Mutex<Option<Cache>>>);

impl Plugin for FailAfterCache {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<CachePlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let cache = ctx.require_state::<Cache>()?;
        cache.insert("rollback", &b"value"[..]).await.unwrap();
        assert_eq!(cache.memory_usage().await.unwrap().entries, 1);
        *self.0.lock().unwrap() = Some(cache.as_ref().clone());
        Err(PluginError::message("dependent startup failed"))
    }
}

/// 依赖方写入一条后 start 一直挂起，boot 被外部取消。
struct HangAfterCache(Arc<Mutex<Option<Cache>>>);

impl Plugin for HangAfterCache {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<CachePlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let cache = ctx.require_state::<Cache>()?;
        cache.insert("cancelled", &b"value"[..]).await.unwrap();
        *self.0.lock().unwrap() = Some(cache.as_ref().clone());
        std::future::pending().await
    }
}

/// 两轮 drain 期间读写 cache，记录是否一直可用。
struct DrainProbe(Arc<Mutex<Vec<&'static str>>>);

impl DrainProbe {
    async fn probe(
        &self,
        ctx: &PluginStop,
        round: &'static str,
    ) -> kxed_core::plugin::PluginResult {
        let cache = ctx.require_state::<Cache>()?;
        cache.insert(round, &b"drain"[..]).await.unwrap();
        if cache.get(round).await.unwrap().is_some()
            && cache.get("account:42").await.unwrap().is_some()
        {
            self.0.lock().unwrap().push(round);
        }
        Ok(())
    }
}

impl Plugin for DrainProbe {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<CachePlugin>();
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.probe(&ctx, "begin_drain").await
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.probe(&ctx, "drain").await
    }
}

#[tokio::test]
async fn lifecycle_publishes_zero_copy_values_and_clears_on_shutdown() {
    let rounds = Arc::new(Mutex::new(Vec::new()));
    let mut manager = manager();
    manager.register(DrainProbe(rounds.clone())).unwrap();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();

    let cache = manager.app_state().require::<Cache>().unwrap();
    let value: CacheValue = Arc::from(&b"cached-value"[..]);
    cache.insert("account:42", value.clone()).await.unwrap();
    let loaded = cache.get("account:42").await.unwrap().unwrap();
    assert!(Arc::ptr_eq(&value, &loaded));
    assert_eq!(cache.memory_usage().await.unwrap().entries, 1);

    manager.shutdown().await.unwrap();
    assert_eq!(
        *rounds.lock().unwrap(),
        ["begin_drain", "drain"],
        "entries stay readable through both drain rounds"
    );
    assert_eq!(
        cache.memory_usage().await.unwrap(),
        CacheUsage {
            entries: 0,
            weighted_bytes: 0
        }
    );
    assert!(cache.get("account:42").await.unwrap().is_none());
}

#[tokio::test]
async fn invalidation_removes_one_key_or_every_key() {
    let mut manager = manager();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let cache = manager.app_state().require::<Cache>().unwrap();
    for key in ["a", "b", "c"] {
        cache.insert(key, &b"v"[..]).await.unwrap();
    }
    cache.invalidate("a").await.unwrap();
    assert!(cache.get("a").await.unwrap().is_none());
    assert!(cache.get("b").await.unwrap().is_some());
    cache.invalidate_all().await.unwrap();
    assert!(cache.get("b").await.unwrap().is_none());
    assert!(cache.get("c").await.unwrap().is_none());
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_plugin_runs_maintenance_without_further_cache_calls() {
    let mut manager = manager();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();

    let cache = local(&manager.app_state().require::<Cache>().unwrap());
    cache
        .insert(
            Arc::from("idle"),
            Entry::value(Arc::from(&b"value"[..]), None),
        )
        .await;
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while cache.entry_count() == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no maintenance ran after the last cache call"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn later_start_failure_rolls_back_cache_maintenance() {
    let observed = Arc::new(Mutex::new(None));
    let mut manager = manager();
    manager.register(FailAfterCache(observed.clone())).unwrap();
    manager.register(CachePlugin::new()).unwrap();
    assert!(manager.boot().await.is_err());

    let cache = observed.lock().unwrap().take().unwrap();
    let raw = local(&cache);
    assert_eq!((raw.entry_count(), raw.weighted_size()), (0, 0));
    assert!(cache.get("rollback").await.unwrap().is_none());
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_the_started_cache() {
    let observed = Arc::new(Mutex::new(None));
    let mut manager = manager();
    manager.register(HangAfterCache(observed.clone())).unwrap();
    manager.register(CachePlugin::new()).unwrap();
    let boot = tokio::time::timeout(std::time::Duration::from_millis(200), manager.boot()).await;
    assert!(boot.is_err(), "the hanging dependent never finishes start");
    let _ = manager.shutdown().await;
    let cache = observed
        .lock()
        .unwrap()
        .take()
        .expect("the dependent saw the cache");
    assert_eq!(cache.memory_usage().await.unwrap().entries, 0);
}

#[tokio::test]
async fn in_memory_constructor_provides_working_local_cache() {
    let cache = Cache::in_memory();
    assert!(cache.get("missing").await.unwrap().is_none());
    cache.insert("k1", &b"hello"[..]).await.unwrap();
    let val = cache.get("k1").await.unwrap().expect("value present");
    assert_eq!(&val[..], b"hello");
    cache.invalidate("k1").await.unwrap();
    assert!(cache.get("k1").await.unwrap().is_none());
}
