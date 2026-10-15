use super::service_support::settings;
use kxed_core::plugin::PluginManager;
use kxed_core::{ConfigLoader, ProcessLocalSurface, ProcessTopology};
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

async fn try_boot(
    topology: ProcessTopology,
    url: &str,
    acknowledged: bool,
) -> Result<PluginManager, String> {
    if acknowledged {
        topology.allow_process_local(ProcessLocalSurface::TaskStorage);
    }
    let config = SqlTaskStoreConfig {
        url: url.to_owned().into(),
        namespace: uuid::Uuid::new_v4().to_string(),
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
    manager.boot().await.map_err(|error| error.to_string())?;
    Ok(manager)
}

async fn boot(topology: ProcessTopology, url: &str, acknowledged: bool) -> PluginManager {
    try_boot(topology, url, acknowledged).await.unwrap()
}

fn observed(manager: &PluginManager) -> (TaskStoreScope, String) {
    let scope = manager.app_state().require::<TaskStoreScope>().unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    (scope.as_ref().clone(), service.render_metrics())
}

/// 预检与 build 同一判据：内存与相对路径 SQLite 报 task_storage 面，绝对路径与内存模式不报。
#[test]
fn the_reported_surface_follows_the_storage_url() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let surfaces = |plugin: TaskPlugin| {
        let uses = plugin.process_local_surfaces(&probe).unwrap();
        uses.into_iter()
            .map(|used| used.surface)
            .collect::<Vec<_>>()
    };
    let sql = |url: &str| {
        TaskPlugin::new(settings()).with_sql_storage(SqlTaskStoreConfig {
            url: url.to_owned().into(),
            ..Default::default()
        })
    };
    for url in ["sqlite::memory:", "sqlite://tasks.sqlite?mode=rwc"] {
        assert_eq!(
            surfaces(sql(url)),
            [ProcessLocalSurface::TaskStorage],
            "{url}"
        );
    }
    assert!(surfaces(sql("sqlite:///var/lib/kxed/tasks.sqlite?mode=rwc")).is_empty());
    assert!(surfaces(TaskPlugin::new(settings())).is_empty());
}

/// 启动时已在集群中的分裂存储在 build 阶段拒绝，连接之前就失败，错误给出共享存储与承认键两个出路。
#[tokio::test]
async fn a_process_local_store_fails_closed_when_the_process_starts_in_a_cluster() {
    let relative = format!("s2-scope-{}.sqlite", uuid::Uuid::new_v4());
    for url in [
        "sqlite::memory:".to_owned(),
        format!("sqlite://{relative}?mode=rwc"),
    ] {
        let error = match try_boot(ProcessTopology::cluster(), &url, false).await {
            Ok(_) => panic!("{url} started in a cluster"),
            Err(error) => error,
        };
        assert!(
            error.contains("fabric.allow_process_local = [\"task_storage\"]"),
            "{error}"
        );
        assert!(error.contains("shared PostgreSQL"), "{error}");
    }
    assert!(!std::path::Path::new(&relative).exists());
}

#[tokio::test]
async fn an_acknowledged_in_memory_store_starts_in_a_cluster_without_degradation() {
    let mut manager = boot(ProcessTopology::cluster(), "sqlite::memory:", true).await;
    let (scope, metrics) = observed(&manager);
    assert_eq!(scope.locality(), TaskStoreLocality::SqliteInMemory);
    assert!(scope.is_clustered());
    assert!(scope.is_acknowledged());
    assert!(!scope.is_degraded());
    assert!(
        metrics.contains("kxed_task_storage_degraded 0\n"),
        "{metrics}"
    );
    manager.shutdown().await.unwrap();
}

/// 显式内存模式经 Fabric 路由跨进程可见，不按存储分裂判定，集群中照常启动。
#[tokio::test]
async fn the_explicit_memory_mode_starts_in_a_cluster() {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::cluster())
        .unwrap();
    manager.register(TaskPlugin::new(settings())).unwrap();
    manager.boot().await.unwrap();
    let (scope, _) = observed(&manager);
    assert_eq!(scope.locality(), TaskStoreLocality::Memory);
    assert!(!scope.is_degraded());
    manager.shutdown().await.unwrap();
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
