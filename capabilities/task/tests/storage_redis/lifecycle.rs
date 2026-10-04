use super::service_support::{options, settings, settled, Host, Probe, ProbeState};
use super::support::Fixture;
use kxed_core::plugin::{Plugin, PluginDependencies, PluginFuture, PluginManager, PluginReady};
use kxed_task::storage::TaskStore;
use kxed_task::{TaskOutcome, TaskPlugin, TaskService};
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
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn plugin_activation_rollback_and_shutdown_own_connections_without_losing_tasks() {
    let fixture = Fixture::new().await;
    let original = Host::new(Arc::new(fixture.store.clone()), 0).await;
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
    for fail in [true, false] {
        let mut manager = PluginManager::new();
        manager
            .provide_framework_state(kxed_core::ConfigLoader::testing().load().unwrap())
            .unwrap();
        let state = manager.provide(ProbeState::new(2)).unwrap();
        manager
            .register(TaskPlugin::new(settings()).with_redis_storage(fixture.config.clone()))
            .unwrap();
        if fail {
            manager.register(FailReadiness).unwrap();
        }
        manager.build().unwrap();
        manager.start().await.unwrap();
        let service = manager.app_state().require::<TaskService>().unwrap();
        service.register_normal::<Probe>().unwrap();
        tokio::time::sleep(Duration::from_millis(350)).await;
        assert!(state.attempts.lock().unwrap().is_empty());
        assert!(fixture
            .store
            .inspect(task.id())
            .await
            .unwrap()
            .found()
            .unwrap()
            .lease
            .is_none());
        if fail {
            assert!(manager.ready().await.is_err());
        } else {
            manager.ready().await.unwrap();
            let result = tokio::time::timeout(Duration::from_secs(5), settled(&task))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((2, 0)));
            manager.shutdown().await.unwrap();
        }
        assert!(matches!(
            service.lookup::<Probe>(task.id()).await,
            Err(kxed_task::TaskLookupError::Storage(_))
        ));
        fixture.store.health().await.unwrap();
    }
    fixture.close().await;
}
