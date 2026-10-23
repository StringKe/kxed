//! drain 窗口在 Redis 存储上的结局，对照 `storage_sql/faults/drain.rs` 与 `shutdown.rs` 里不需要注入存储故障的场景。

use super::service_support::{settings, until, Host, Probe, ProbeState, EVENT_LIMIT};
use super::support::Fixture;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::{UNTESTED_DEADLINE as RETRY_AFTER, UNTESTED_LEASE};
use kxed_task::storage::TaskStore;
use kxed_task::{
    CancellationToken, RetryPolicy, TaskId, TaskPlugin, TaskService, TaskSettings, TaskStatus,
    TaskSubmitError,
};
use std::sync::Arc;
use std::time::Duration;

fn failing_once() -> Probe {
    Probe {
        wait: false,
        failures: 1,
    }
}

fn long_lease() -> TaskSettings {
    let mut config = settings();
    config.storage_lease_duration = RETRY_AFTER;
    config
}

/// 停机先关外部接纳再开始等待：带已取消令牌的提交从「取消在先」变成 `Closed`，就是退出已开始的见证，且不写入任何记录。
async fn until_external_closed(service: &TaskService) {
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let submit = service
                .submit(failing_once())
                .cancellation(cancelled.clone());
            match submit.await.map(|_| ()) {
                Err(TaskSubmitError::Closed) => return,
                Err(TaskSubmitError::CancelledBeforeAdmission) => {
                    tokio::time::sleep(Duration::from_millis(5)).await
                }
                other => panic!("{other:?}"),
            }
        }
    })
    .await
    .expect("external admission never closed");
}

/// 第一次 attempt 失败后记录回到 Scheduled，带下一次 attempt 的重试检查点。
async fn retry_scheduled(store: &dyn TaskStore, id: TaskId) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while store.get(id).await.unwrap().unwrap().status != TaskStatus::Scheduled {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

async fn released(store: &dyn TaskStore, id: TaskId) {
    let record = store.inspect(id).await.unwrap().found().unwrap();
    assert_eq!(record.status, TaskStatus::Scheduled);
    assert!(record.lease.is_none());
}

/// 下一次 attempt 晚于 drain 窗口的重试等待随 drain 开始交还：drain 不等到超时，记录保留重试检查点。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL (task-kv round)"]
async fn a_retry_due_after_the_drain_window_is_released_when_the_drain_starts() {
    let fixture = Fixture::new().await;
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, long_lease()).await;
    let task = host
        .service
        .submit(failing_once())
        .max_result(128)
        .key("redis-drain-retry")
        .retry(RetryPolicy::fixed(2, RETRY_AFTER).idempotent())
        .await
        .unwrap();
    retry_scheduled(&fixture.store, task.id()).await;
    host.service
        // 窗口是被测对象：远在窗口之后的重试等待必须随 drain 开始交还，而不是撑到窗口结束。
        .drain_for(Duration::from_secs(1))
        .await
        .expect("the retry cannot run inside the window and must not hold the drain");
    released(&fixture.store, task.id()).await;
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0]);
    host.service.shutdown().await.unwrap();
    fixture.close().await;
}

/// 同一场景经 PluginManager 停机：1s 的停机期限内交还，不以超时结束。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL (task-kv round)"]
async fn plugin_shutdown_releases_a_retry_due_after_the_drain_window_without_a_timeout() {
    let fixture = Fixture::new().await;
    let mut manager = PluginManager::new();
    manager.provide(ProbeState::new(1)).unwrap();
    // 停机期限是被测对象：重试等待在期限内交还，停机不以超时结束。
    manager.set_shutdown_timeout(Duration::from_secs(1));
    let store = Arc::new(fixture.reconnect().await);
    manager
        .register(TaskPlugin::new(long_lease()).with_storage(store.clone()))
        .unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    manager.ready().await.unwrap();
    let task = service
        .submit(failing_once())
        .max_result(128)
        .key("redis-plugin-drain-retry")
        .retry(RetryPolicy::fixed(2, RETRY_AFTER).idempotent())
        .await
        .unwrap();
    retry_scheduled(&fixture.store, task.id()).await;
    manager
        .shutdown()
        .await
        .expect("a retry due after the drain window is released when the drain starts");
    released(&fixture.store, task.id()).await;
    store.close().await.unwrap();
    fixture.close().await;
}

/// 在跑的 Task 在 drain 窗口内放行：停机等它结算成功，而不是把它交还。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL (task-kv round)"]
async fn plugin_drain_waits_for_a_running_task_that_finishes_inside_the_window() {
    let fixture = Fixture::new().await;
    let mut config = settings();
    config.storage_lease_duration = UNTESTED_LEASE;
    config.control_timeout = Some(RETRY_AFTER);
    let mut manager = PluginManager::new();
    manager.provide(ProbeState::new(1)).unwrap();
    manager.set_shutdown_timeout(RETRY_AFTER * 4 / 3);
    let store = Arc::new(fixture.reconnect().await);
    manager
        .register(TaskPlugin::new(config).with_storage(store.clone()))
        .unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    manager.ready().await.unwrap();
    let state = manager.app_state().require::<ProbeState>().unwrap();
    let task = service
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| !state.attempts.lock().unwrap().is_empty()).await;
    let (release, observed) = (state.clone(), service.clone());
    tokio::spawn(async move {
        until_external_closed(&observed).await;
        release.gate.add_permits(1);
    });
    manager
        .shutdown()
        .await
        .expect("the running Task finishes inside the drain window");
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(record.status, TaskStatus::Succeeded);
    store.close().await.unwrap();
    fixture.close().await;
}
