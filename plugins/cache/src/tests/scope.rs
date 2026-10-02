use crate::{CachePlugin, CacheScope};
use kxed_core::plugin::PluginManager;
use kxed_core::{ConfigLoader, ProcessTopology};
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

async fn boot_scope(topology: ProcessTopology, acknowledged: bool) -> CacheScope {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(
            ConfigLoader::testing()
                .with_override("cache.allow_process_local_in_cluster", acknowledged)
                .unwrap()
                .load()
                .unwrap(),
        )
        .unwrap();
    manager.provide_framework_state(topology).unwrap();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let scope = manager.app_state().require::<CacheScope>().unwrap();
    manager.shutdown().await.unwrap();
    scope.as_ref().clone()
}

#[tokio::test]
async fn a_process_local_cache_reports_degraded_only_in_an_unacknowledged_cluster() {
    let single = boot_scope(ProcessTopology::single_process(), false).await;
    assert!(!single.clustered());
    assert!(!single.is_degraded());

    let clustered = boot_scope(ProcessTopology::cluster(), false).await;
    assert!(clustered.clustered());
    assert!(!clustered.acknowledged());
    assert!(clustered.is_degraded());

    let acknowledged = boot_scope(ProcessTopology::cluster(), true).await;
    assert!(acknowledged.clustered());
    assert!(acknowledged.acknowledged());
    assert!(!acknowledged.is_degraded());
}

#[tokio::test]
async fn a_member_joining_after_start_turns_the_scope_degraded() {
    let topology = ProcessTopology::single_process();
    let scope = boot_scope(topology.clone(), false).await;
    assert!(!scope.is_degraded());
    topology.mark_clustered();
    assert!(scope.clustered());
    assert!(scope.is_degraded());
}

/// 启动时已 clustered 在 start 时写一条 warn；N=1 不写。
#[tokio::test]
async fn the_degraded_warning_is_written_once_at_start_in_a_cluster() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();

    boot_scope(ProcessTopology::single_process(), false).await;
    assert_eq!(warnings.count(), 0);

    boot_scope(ProcessTopology::cluster(), false).await;
    assert_eq!(warnings.count(), 1);
}

/// 运行期被远端加入时只在 latch 翻转那一刻写一次，重复标记不再写。
#[tokio::test]
async fn a_late_join_writes_the_degraded_warning_exactly_once() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();
    let topology = ProcessTopology::single_process();
    boot_scope(topology.clone(), false).await;
    assert_eq!(warnings.count(), 0);

    topology.mark_clustered();
    topology.mark_clustered();
    assert_eq!(warnings.count(), 1);
}

/// 显式承认进程内语义后，启动即 clustered 与运行期加入都不写 warn。
#[tokio::test]
async fn an_acknowledged_cache_never_writes_the_degraded_warning() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();
    boot_scope(ProcessTopology::cluster(), true).await;

    let topology = ProcessTopology::single_process();
    boot_scope(topology.clone(), true).await;
    topology.mark_clustered();
    assert_eq!(warnings.count(), 0);
}
