use super::service_support::settings;
use kxed_core::plugin::PluginManager;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_task::storage::{SqlTaskStoreConfig, TaskStoreLocality, TaskStoreScope};
use kxed_task::{TaskPlugin, TaskService};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// 只数本 crate 的 warn；`set_default` 装在 current-thread runtime 上，plugin start 与 latch 翻转都在同一线程。
#[derive(Clone, Default)]
struct Warnings(Arc<AtomicUsize>);

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_task")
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

async fn boot(topology: ProcessTopology, url: &str, acknowledged: bool) -> PluginManager {
    let config = SqlTaskStoreConfig {
        url: url.to_owned().into(),
        namespace: uuid::Uuid::new_v4().to_string(),
        allow_process_local_in_cluster: acknowledged,
        ..Default::default()
    };
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.provide_framework_state(topology).unwrap();
    manager
        .register(TaskPlugin::new(settings()).with_sql_storage(config))
        .unwrap();
    manager.boot().await.unwrap();
    manager
}

fn observed(manager: &PluginManager) -> (TaskStoreScope, String) {
    let scope = manager.app_state().require::<TaskStoreScope>().unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    (scope.as_ref().clone(), service.render_metrics())
}

#[tokio::test]
async fn an_in_memory_store_is_degraded_only_in_an_unacknowledged_cluster() {
    for (acknowledged, degraded) in [(false, true), (true, false)] {
        let mut manager = boot(ProcessTopology::cluster(), "sqlite::memory:", acknowledged).await;
        let (scope, metrics) = observed(&manager);
        assert_eq!(scope.locality(), TaskStoreLocality::SqliteInMemory);
        assert!(scope.clustered());
        assert_eq!(scope.acknowledged(), acknowledged);
        assert_eq!(scope.is_degraded(), degraded);
        let gauge = format!("kxed_task_storage_degraded {}\n", u8::from(degraded));
        assert!(metrics.contains(&gauge), "{metrics}");
        manager.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn a_member_joining_after_start_turns_the_store_degraded_and_warns_once() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    let topology = ProcessTopology::single_process();
    let mut manager = boot(topology.clone(), "sqlite::memory:", false).await;
    let (scope, metrics) = observed(&manager);
    assert!(!scope.is_degraded());
    assert!(
        metrics.contains("kxed_task_storage_degraded 0\n"),
        "{metrics}"
    );
    assert_eq!(warnings.0.load(Ordering::SeqCst), 0);
    topology.mark_clustered();
    topology.mark_clustered();
    let (scope, metrics) = observed(&manager);
    assert!(scope.is_degraded());
    assert!(
        metrics.contains("kxed_task_storage_degraded 1\n"),
        "{metrics}"
    );
    assert_eq!(warnings.0.load(Ordering::SeqCst), 1);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_absolute_sqlite_path_is_not_degraded_in_a_cluster() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let mut manager = boot(ProcessTopology::cluster(), &url, false).await;
    let (scope, metrics) = observed(&manager);
    assert_eq!(scope.locality(), TaskStoreLocality::SqliteAbsolutePath);
    assert!(!scope.is_degraded());
    assert!(
        metrics.contains("kxed_task_storage_degraded 0\n"),
        "{metrics}"
    );
    manager.shutdown().await.unwrap();
}
