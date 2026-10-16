use crate::{CacheLocality, CachePlugin, CacheScope};
use kxed_core::plugin::{PluginManager, PluginResult};
use kxed_core::{ConfigLoader, ProcessLocalSurface, ProcessTopology};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// 只数本 crate 的 warn；`set_default` 装在 current-thread runtime 上，plugin start 在同一线程执行。
#[derive(Clone, Default)]
struct Warnings(Arc<AtomicUsize>);

impl Warnings {
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_plugin_cache")
    }

    fn event(&self, event: &Event<'_>) {
        if *event.metadata().level() == Level::WARN {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

async fn boot_scope(topology: ProcessTopology, acknowledged: bool) -> PluginResult<CacheScope> {
    if acknowledged {
        topology.allow_process_local(ProcessLocalSurface::Cache);
    }
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing().load().unwrap();
    manager.provide_framework_state(config).unwrap();
    manager.provide_framework_state(topology).unwrap();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await?;
    let scope = manager.app_state().require::<CacheScope>().unwrap();
    manager.shutdown().await.unwrap();
    Ok(scope.as_ref().clone())
}

/// 启动时已在集群里且未承认：start 失败，错误给出两个出路；承认后正常启动。
#[tokio::test]
async fn an_unacknowledged_process_local_cache_refuses_to_start_in_a_cluster() {
    let error = boot_scope(ProcessTopology::cluster(), false)
        .await
        .expect_err("must fail closed")
        .to_string();
    assert!(
        error.contains("redis.url") && error.contains("fabric.allow_process_local = [\"cache\"]"),
        "{error}"
    );

    let acknowledged = boot_scope(ProcessTopology::cluster(), true).await.unwrap();
    assert!(acknowledged.is_clustered());
    assert!(acknowledged.is_acknowledged());
    assert!(!acknowledged.is_degraded());
    assert_eq!(acknowledged.locality(), CacheLocality::ProcessLocal);

    let single = boot_scope(ProcessTopology::single_process(), false)
        .await
        .unwrap();
    assert!(!single.is_clustered());
    assert!(!single.is_degraded());
    assert!(single.render_metrics().contains("kxed_cache_degraded 0\n"));
}

/// 预检与 start 同一判据：缺省 `memory` 报 cache 面，注册了提供连接池的 `RedisPlugin` 也一样。
#[test]
fn the_reported_surface_follows_the_cache_backend() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let config = |backend: &str| {
        ConfigLoader::testing()
            .with_override("cache.backend", backend)
            .unwrap()
            .with_override("redis.url", "redis://127.0.0.1:1")
            .unwrap()
            .load()
            .unwrap()
    };
    let uses = CachePlugin::new()
        .process_local_surfaces(&ProcessLocalProbe::new(config("memory"), Vec::new()))
        .unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::Cache);
    let missing = ProcessLocalProbe::new(config("redis"), Vec::new());
    assert!(CachePlugin::new().process_local_surfaces(&missing).is_err());
    #[cfg(feature = "storage-redis")]
    {
        let registered = || {
            vec![kxed_core::plugin::PluginId::of::<
                kxed_plugin_redis::RedisPlugin,
            >()]
        };
        let pooled = ProcessLocalProbe::new(config("memory"), registered());
        assert_eq!(
            CachePlugin::new()
                .process_local_surfaces(&pooled)
                .unwrap()
                .len(),
            1
        );
        let shared = ProcessLocalProbe::new(config("redis"), registered());
        assert!(CachePlugin::new()
            .process_local_surfaces(&shared)
            .unwrap()
            .is_empty());
    }
}

/// 运行期被远端加入不关掉正在运行的进程：只判降级、置 gauge 并写一次 warn。
#[tokio::test]
async fn a_member_joining_after_start_degrades_without_failing() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();
    let topology = ProcessTopology::single_process();
    let scope = boot_scope(topology.clone(), false).await.unwrap();
    assert!(!scope.is_degraded());
    assert_eq!(warnings.count(), 0);

    topology.mark_clustered();
    topology.mark_clustered();
    assert!(scope.is_clustered());
    assert!(scope.is_degraded());
    assert!(scope.render_metrics().contains("kxed_cache_degraded 1\n"));
    assert_eq!(warnings.count(), 1);
}

/// 显式承认进程内语义后，启动即 clustered 与运行期加入都不写 warn，gauge 保持 0。
#[tokio::test]
async fn an_acknowledged_cache_never_writes_the_degraded_warning() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();
    boot_scope(ProcessTopology::cluster(), true).await.unwrap();

    let topology = ProcessTopology::single_process();
    let scope = boot_scope(topology.clone(), true).await.unwrap();
    topology.mark_clustered();
    assert_eq!(warnings.count(), 0);
    assert!(scope.render_metrics().contains("kxed_cache_degraded 0\n"));
    assert_eq!(CacheScope::idle_metrics(), scope.render_metrics());
}
