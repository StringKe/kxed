use super::super::service_support::{settings, Probe};
use super::super::support::Fixture;
use kxed_core::audit::{within_actor, Actor};
use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use kxed_runtime::task::storage::{RedisTaskStoreConfig, TaskStore, TaskStoreError};
use kxed_runtime::task::{TaskId, TaskPlugin, TaskService, TaskSubmitError};
use std::future::IntoFuture;
use std::time::Duration;

/// `RedisTaskStoreConfig.actor_id` 保持默认 bigint，actor id 类型只能来自 TaskPlugin 读到的 `[audit]`。
async fn plugin_with_audit(storage: RedisTaskStoreConfig, actor_id_type: &str) -> PluginManager {
    let config = ConfigLoader::testing()
        .with_override("audit.actor_id_type", actor_id_type)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .register(TaskPlugin::new(settings()).with_redis_storage(storage))
        .unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    manager.ready().await.unwrap();
    manager
}

async fn submit_as(manager: &PluginManager, actor: Actor) -> Result<TaskId, TaskSubmitError> {
    let service = manager.app_state().require::<TaskService>().unwrap();
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let submitted = service
        .submit(probe)
        .max_result(128)
        .after(Duration::from_secs(60));
    within_actor(actor, submitted.into_future())
        .await
        .map(|handle| handle.id())
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn task_plugin_stamps_redis_actors_with_the_audit_actor_id_type() {
    let fixture = Fixture::new().await;
    let mut manager = plugin_with_audit(fixture.config.clone(), "uuid").await;
    let owner = Actor::new("admin", "67e55044-10b1-426f-9247-bb680e5fe0c8").unwrap();
    let id = submit_as(&manager, owner.clone()).await.unwrap();
    let stored = fixture.store.get(id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, owner);
    let numeric = Actor::new("admin", "42").unwrap();
    assert_eq!(
        submit_as(&manager, numeric).await,
        Err(TaskSubmitError::Storage(TaskStoreError::InvalidRecord))
    );
    manager.shutdown().await.unwrap();
    fixture.close().await;
}
