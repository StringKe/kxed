use super::service_support::{options, settings, settled, Host, Probe, ProbeState};
use super::support::DatabaseFixture;
use kxed_core::plugin::{Plugin, PluginDependencies, PluginFuture, PluginManager, PluginReady};
use kxed_task::storage::{CronStore, SqlTaskStore, TaskStore};
use kxed_task::{TaskOutcome, TaskPlugin, TaskService, TaskServiceError, TaskStatus};
use std::sync::Arc;
use std::time::Duration;

struct FailReadiness;

impl Plugin for FailReadiness {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.after::<TaskPlugin>();
    }

    fn ready<'a>(&'a mut self, _: PluginReady) -> PluginFuture<'a> {
        Box::pin(async { Err("readiness probe".into()) })
    }
}

#[tokio::test]
async fn recovery_waits_for_activation_and_readiness_failure_does_not_claim_work() {
    let fixture = DatabaseFixture::new().await;
    let original = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let plan = original
        .service
        .schedule_cron(
            Probe {
                wait: false,
                failures: 0,
            },
            super::cron_service::future_once(&fixture).await,
            options(),
        )
        .await
        .unwrap();
    let first_due = fixture
        .store
        .get_cron(plan.id())
        .await
        .unwrap()
        .unwrap()
        .next_due_unix_millis
        .unwrap();
    let task = original
        .service
        .submit_after(
            Probe {
                wait: false,
                failures: 0,
            },
            Duration::from_millis(300),
            options(),
        )
        .await
        .unwrap();
    original.service.shutdown().await.unwrap();
    let mut manager = PluginManager::new();
    let state = manager.provide(ProbeState::new(2)).unwrap();
    manager
        .register(TaskPlugin::new(settings()).with_storage(Arc::new(fixture.reconnect().await)))
        .unwrap();
    manager.register(FailReadiness).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    let now = fixture.store.clock_unix_millis().await.unwrap();
    tokio::time::sleep(Duration::from_millis(
        (first_due + 100 - now).max(350) as u64
    ))
    .await;
    assert_eq!(
        fixture
            .store
            .get_cron(plan.id())
            .await
            .unwrap()
            .unwrap()
            .next_due_unix_millis,
        Some(first_due)
    );
    assert!(plan
        .occurrences(kxed_task::CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    let record = fixture.store.inspect(task.id()).await.unwrap().unwrap();
    assert_eq!(record.status, TaskStatus::Scheduled);
    assert!(record.lease.is_none());
    assert!(state.attempts.lock().unwrap().is_empty());
    assert!(manager.ready().await.is_err());
    assert!(fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .unwrap()
        .lease
        .is_none());
    let mut active = PluginManager::new();
    active.provide(ProbeState::new(3)).unwrap();
    active
        .register(TaskPlugin::new(settings()).with_storage(Arc::new(fixture.reconnect().await)))
        .unwrap();
    active.build().unwrap();
    active.start().await.unwrap();
    let service = active.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    active.ready().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((3, 0)));
    let occurrences = super::cron_service::wait_occurrences(&plan, 1).await;
    let result = tokio::time::timeout(Duration::from_secs(5), settled(occurrences[0].handle()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((3, 0)));
    active.shutdown().await.unwrap();
}

#[tokio::test]
async fn storage_health_and_lease_timing_fail_closed_before_starting_execution() {
    let fixture = DatabaseFixture::new().await;
    let mut invalid = settings();
    invalid.control_deadline = invalid.storage_lease_duration;
    assert!(matches!(
        TaskService::with_storage(invalid, Default::default(), Arc::new(fixture.store.clone()))
            .await,
        Err(TaskServiceError::Settings(_))
    ));
    fixture.database.clone().close().await.unwrap();
    let stopped: Arc<dyn TaskStore> = Arc::new(fixture.store.clone());
    assert!(matches!(
        TaskService::with_storage(settings(), Default::default(), stopped.clone()).await,
        Err(TaskServiceError::Storage(_))
    ));
    let mut manager = PluginManager::new();
    manager
        .register(TaskPlugin::new(settings()).with_storage(stopped))
        .unwrap();
    assert!(manager.boot().await.is_err());
    assert!(manager.app_state().get::<TaskService>().is_none());
    let store: SqlTaskStore = fixture.reconnect().await;
    store.health().await.unwrap();
}

#[tokio::test]
async fn plugin_owned_sql_connections_close_on_shutdown_and_readiness_rollback() {
    for fail_ready in [false, true] {
        let fixture = DatabaseFixture::new().await;
        let config = kxed_task::storage::SqlTaskStoreConfig {
            url: fixture.url.clone().into(),
            namespace: fixture.namespace.clone(),
            ..Default::default()
        };
        let mut manager = PluginManager::new();
        manager.provide(ProbeState::new(1)).unwrap();
        manager
            .register(TaskPlugin::new(settings()).with_sql_storage(config))
            .unwrap();
        if fail_ready {
            manager.register(FailReadiness).unwrap();
        }
        manager.build().unwrap();
        manager.start().await.unwrap();
        let service = manager.app_state().require::<TaskService>().unwrap();
        service.register_normal::<Probe>().unwrap();
        let id = if fail_ready {
            assert!(manager.ready().await.is_err());
            kxed_task::TaskId::from_bytes([1; 16])
        } else {
            manager.ready().await.unwrap();
            let task = service
                .submit_after(
                    Probe {
                        wait: false,
                        failures: 0,
                    },
                    Duration::from_secs(60),
                    options(),
                )
                .await
                .unwrap();
            let id = task.id();
            manager.shutdown().await.unwrap();
            assert_eq!(
                fixture.store.inspect(id).await.unwrap().unwrap().status,
                TaskStatus::Scheduled
            );
            id
        };
        assert!(matches!(
            service.lookup::<Probe>(id).await,
            Err(kxed_task::TaskLookupError::Storage(_))
        ));
        fixture.store.health().await.unwrap();
    }
}
