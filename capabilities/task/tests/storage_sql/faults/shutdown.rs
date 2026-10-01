use super::super::service_support::{options, settings, until, Host, Probe, ProbeState};
use super::super::support::{retry_checkpoint, retrying, DatabaseFixture};
use super::FaultStore;
use kxed_core::plugin::PluginManager;
use kxed_task::storage::TaskStore;
use kxed_task::{InstanceTrigger, TaskPlugin, TaskService, TaskStatus};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn plugin_shutdown_releases_a_retry_due_after_the_drain_window_without_a_timeout() {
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
    manager
        .shutdown()
        .await
        .expect("a retry due after the drain window is released when the drain starts");
    let record = fixture.store.inspect(task.id()).await.unwrap().unwrap();
    assert_eq!(record.status, TaskStatus::Scheduled);
    assert!(record.lease.is_none());
}

/// handler 已返回、终态提交暂时失败时停机：先在控制时限内提交终态，而不是写回未开始让下一个 owner 重跑。
#[tokio::test]
async fn shutdown_commits_a_result_that_is_already_in_hand() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.fail_finishes.store(usize::MAX, Ordering::Release);
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(30);
    config.storage_poll_interval = Duration::from_secs(5);
    let host = Host::with_settings(store.clone(), 1, config).await;
    let task = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    until(|| store.finish_calls.load(Ordering::Acquire) >= 1).await;
    store.fail_finishes.store(0, Ordering::Release);
    host.service
        .shutdown_for(Duration::from_secs(3))
        .await
        .unwrap();
    let record = fixture.store.inspect(task.id()).await.unwrap().unwrap();
    assert_eq!(record.status, TaskStatus::Succeeded);
    assert_eq!(host.state.attempts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn shutdown_commits_a_graph_result_that_is_already_in_hand() {
    use super::super::graph_service::support::{Fold, Host as GraphHost};
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.fail_finishes.store(usize::MAX, Ordering::Release);
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(30);
    config.storage_poll_interval = Duration::from_secs(5);
    let host = GraphHost::new(store.clone(), 1, config).await;
    let task = host
        .service
        .submit(Fold::new(0), InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| store.finish_calls.load(Ordering::Acquire) >= 1).await;
    store.fail_finishes.store(0, Ordering::Release);
    host.service
        .shutdown_for(Duration::from_secs(3))
        .await
        .unwrap();
    let record = fixture.store.inspect(task.id()).await.unwrap().unwrap();
    assert_eq!(record.status, TaskStatus::Succeeded);
    assert_eq!(host.stages.reducers.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn plugin_drain_keeps_a_window_when_the_release_reservation_exceeds_the_budget() {
    let fixture = DatabaseFixture::new().await;
    let mut settings = settings();
    settings.control_deadline = Duration::from_secs(3);
    settings.storage_lease_duration = Duration::from_secs(30);
    let mut manager = PluginManager::new();
    manager.provide(ProbeState::new(1)).unwrap();
    manager.set_shutdown_timeout(Duration::from_secs(2));
    manager
        .register(
            TaskPlugin::new(settings).with_storage(std::sync::Arc::new(fixture.store.clone())),
        )
        .unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    manager.ready().await.unwrap();
    let state = manager.app_state().require::<ProbeState>().unwrap();
    let task = service
        .submit(
            Probe {
                wait: true,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    until(|| !state.attempts.lock().unwrap().is_empty()).await;
    let release = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        release.gate.add_permits(1);
    });
    manager
        .shutdown()
        .await
        .expect("the running Task finishes inside the drain window");
    let record = fixture.store.inspect(task.id()).await.unwrap().unwrap();
    assert_eq!(record.status, kxed_task::TaskStatus::Succeeded);
}
