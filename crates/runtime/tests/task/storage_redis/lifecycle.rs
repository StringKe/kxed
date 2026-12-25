use super::service_support::{Host, Probe, ProbeState, settings, settled};
use super::support::{Fixture, until_async};
use fred::interfaces::LuaInterface;
use kxed_core::plugin::{Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun};
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{TaskId, TaskOutcome, TaskPlugin, TaskService};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn unix_now_ms() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

/// 元数据的 `generation` 每次领取加一，是未就绪阶段有没有领取过的因果见证。
async fn claims(fixture: &Fixture, id: TaskId) -> u64 {
    let key = format!("{}:task:{id}", fixture.base());
    let metadata: String = fixture
        .client
        .eval(
            "return redis.call('HGET', KEYS[1], 'm')",
            vec![key],
            Vec::<String>::new(),
        )
        .await
        .unwrap();
    let record: serde_json::Value = serde_json::from_str(&metadata).unwrap();
    record["generation"].as_str().unwrap().parse().unwrap()
}

struct FailReadiness;
impl Plugin for FailReadiness {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.after::<TaskPlugin>();
    }
    async fn ready(&mut self, _: PluginRun) -> PluginResult {
        Err("readiness probe".into())
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn plugin_activation_rollback_and_shutdown_own_connections_without_losing_tasks() {
    let fixture = Fixture::new().await;
    let original = Host::new(Arc::new(fixture.store.clone()), 0).await;
    let task = original
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .after(Duration::from_millis(300))
        .await
        .unwrap();
    let task_due = unix_now_ms() + 300;
    original.service.shutdown().await.unwrap();
    // 到期时刻由提交方按本机时钟写入，task_due 不早于它；存储时钟越过它再过几个领取轮询间隔，未就绪的进程仍不得领取。
    let poll = i64::try_from(settings().storage_poll_interval().as_millis()).unwrap();
    let claimable_at = task_due + 5 * poll;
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
        until_async(async || fixture.store.clock().await.unwrap() >= claimable_at).await;
        assert!(state.attempts.lock().unwrap().is_empty());
        assert_eq!(
            claims(&fixture, task.id()).await,
            0,
            "a process that is not ready claimed the Task"
        );
        assert!(
            fixture
                .store
                .inspect(task.id())
                .await
                .unwrap()
                .found()
                .unwrap()
                .lease
                .is_none()
        );
        if fail {
            assert!(manager.ready().await.is_err());
        } else {
            manager.ready().await.unwrap();
            let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((2, 0)));
            manager.shutdown().await.unwrap();
        }
        assert!(matches!(
            service.lookup_task::<Probe>(task.id()).await,
            Err(kxed_runtime::task::TaskLookupError::Storage(_))
        ));
        fixture.store.health().await.unwrap();
    }
    fixture.close().await;
}
