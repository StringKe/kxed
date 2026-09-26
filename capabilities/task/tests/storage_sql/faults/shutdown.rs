use super::super::service_support::{settings, Probe, ProbeState};
use super::super::support::{retry_checkpoint, retrying, DatabaseFixture};
use super::FaultStore;
use kxed_core::plugin::PluginManager;
use kxed_task::storage::TaskStore;
use kxed_task::{InstanceTrigger, TaskPlugin, TaskService};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn plugin_shutdown_releases_a_retry_that_outlasts_the_drain_window() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.reconnect().await);
    store.slow_release_millis.store(100, Ordering::Release);
    let mut settings = settings();
    settings.storage_lease_duration = Duration::from_secs(30);
    let mut manager = PluginManager::new();
    manager.provide(ProbeState::new(1)).unwrap();
    manager.set_shutdown_timeout(Duration::from_secs(1));
    manager
        .register(TaskPlugin::new(settings).with_storage(store))
        .unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    manager.ready().await.unwrap();
    let task = service
        .submit(
            Probe {
                wait: false,
                failures: 1,
            },
            InstanceTrigger::Now,
            retrying("drain-window", Duration::from_secs(30)),
        )
        .await
        .unwrap();
    retry_checkpoint(&fixture.store, task.id()).await;
    assert!(
        manager.shutdown().await.is_err(),
        "the retry outlasts the drain window"
    );
    let record = fixture.store.inspect(task.id()).await.unwrap().unwrap();
    assert!(!record.status.is_terminal());
    assert!(record.lease.is_none());
}
