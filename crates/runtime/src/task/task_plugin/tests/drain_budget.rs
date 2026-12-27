use super::super::budget::{DEFAULT_TASK_DRAIN_CAP, drain_budget};
use crate::task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStore};
use crate::task::{
    NormalTask, TaskCtx, TaskMode, TaskPlugin, TaskService, TaskSettings, TaskSpec, TaskStatus,
};
use kxed_core::plugin::PluginManager;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{AppCtxAccess, ConfigLoader};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

const SHORT_TASK_DRAIN_UPPER_BOUND: Duration = Duration::from_secs(2);
const DEDUCTED_SHUTDOWN_UPPER_BOUND: Duration = Duration::from_millis(900);

#[derive(Default)]
struct DrainProbe {
    entered: Notify,
    completed: AtomicBool,
    dropped: AtomicBool,
}

struct DropFlag(Arc<DrainProbe>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.dropped.store(true, Ordering::Release);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TimedTask {
    sleep_ms: u64,
}

impl TaskSpec for TimedTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 64_911;
    const NAME: &'static str = "kxed.task_plugin.drain_budget.timed";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for TimedTask {
    async fn run(self, ctx: &TaskCtx) -> Result<(), String> {
        let probe = ctx
            .state::<DrainProbe>()
            .expect("DrainProbe state must be provided");
        let _flag = DropFlag(probe.clone());
        probe.entered.notify_one();
        tokio::time::sleep(Duration::from_millis(self.sleep_ms)).await;
        probe.completed.store(true, Ordering::Release);
        Ok(())
    }
}

async fn boot_plugin(
    drain_timeout: Duration,
    shutdown_timeout: Duration,
) -> (PluginManager, SqlTaskStore, Arc<DrainProbe>) {
    let config = SqlTaskStoreConfig {
        url: "sqlite::memory:".to_owned().into(),
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let settings = TaskSettings {
        control_timeout: Some(Duration::from_secs(1)),
        storage_poll_interval: Some(Duration::from_millis(50)),
        ..Default::default()
    };
    settings.validate_durable().unwrap();
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(shutdown_timeout);
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(DrainProbe::default())
        .unwrap();
    let probe = manager.app_state().get::<DrainProbe>().unwrap();
    manager
        .register(
            TaskPlugin::new(settings)
                .with_storage(Arc::new(store.clone()))
                .with_drain_timeout(drain_timeout),
        )
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().get::<TaskService>().unwrap();
    service.register_normal::<TimedTask>().unwrap();
    (manager, store, probe)
}

#[test]
fn drain_budget_respects_custom_cap_and_preserves_reserve() {
    let window = Duration::from_secs(60);
    let residual = Duration::from_secs(15);
    let reserve = Duration::from_secs(5);
    assert_eq!(
        drain_budget(window, residual, reserve, DEFAULT_TASK_DRAIN_CAP),
        Duration::from_secs(3)
    );
    assert_eq!(
        drain_budget(window, residual, reserve, Duration::from_secs(20)),
        Duration::from_secs(20)
    );
    assert_eq!(
        drain_budget(window, residual, reserve, Duration::from_secs(300)),
        Duration::from_secs(45)
    );
    assert_eq!(
        drain_budget(window, residual, reserve, Duration::ZERO),
        Duration::ZERO
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn custom_drain_timeout_lets_task_past_default_3s_finish() {
    let (mut manager, store, probe) =
        boot_plugin(Duration::from_secs(6), Duration::from_secs(12)).await;
    let service = manager.app_state().get::<TaskService>().unwrap();
    let handle = service.submit(TimedTask { sleep_ms: 3_300 }).await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, probe.entered.notified())
        .await
        .expect("task entered before shutdown");

    manager.shutdown().await.unwrap();

    assert!(
        probe.completed.load(Ordering::Acquire),
        "task taking 3.3s must finish inside 6s drain_timeout instead of being cut at 3s"
    );
    let record = store.inspect(handle.id()).await.unwrap().found().unwrap();
    assert_eq!(record.status, TaskStatus::Succeeded);
    assert!(record.lease.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn short_drain_timeout_cancels_task_and_releases_durable_lease() {
    let (mut manager, store, probe) =
        boot_plugin(Duration::from_millis(200), Duration::from_secs(5)).await;
    let service = manager.app_state().get::<TaskService>().unwrap();
    let handle = service
        .submit(TimedTask { sleep_ms: 30_000 })
        .await
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, probe.entered.notified())
        .await
        .expect("task entered before shutdown");

    let start = Instant::now();
    manager.shutdown().await.unwrap();
    let elapsed = start.elapsed();

    assert!(
        elapsed < SHORT_TASK_DRAIN_UPPER_BOUND,
        "200ms drain_timeout must not wait 3s, took {elapsed:?}"
    );
    assert!(!probe.completed.load(Ordering::Acquire));
    assert!(probe.dropped.load(Ordering::Acquire));
    let record = store.inspect(handle.id()).await.unwrap().found().unwrap();
    assert!(!record.status.is_terminal(), "{:?}", record.status);
    assert!(
        record.lease.is_none(),
        "timed-out task must release its durable lease cleanly"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retire_elapsed_time_is_deducted_from_task_drain_timeout() {
    let (mut manager, store, probe) =
        boot_plugin(Duration::from_millis(1_500), Duration::from_secs(10)).await;
    let service = manager.app_state().get::<TaskService>().unwrap();
    let handle = service
        .submit(TimedTask { sleep_ms: 30_000 })
        .await
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, probe.entered.notified())
        .await
        .expect("task entered before retire");

    // 模拟 SIGTERM 进入摘流段：在途任务不被提前中断，且排空计时从此刻开始。
    service.begin_shutdown_drain();
    tokio::time::sleep(Duration::from_millis(1_600)).await;
    assert!(
        !probe.dropped.load(Ordering::Acquire),
        "in-flight task must not be interrupted early during retire delay"
    );

    let start = Instant::now();
    manager.shutdown().await.unwrap();
    let elapsed = start.elapsed();

    assert!(
        elapsed < DEDUCTED_SHUTDOWN_UPPER_BOUND,
        "TaskPlugin::drain must deduct elapsed retire time instead of waiting another 1.5s, took {elapsed:?}"
    );
    assert!(probe.dropped.load(Ordering::Acquire));
    let record = store.inspect(handle.id()).await.unwrap().found().unwrap();
    assert!(
        record.lease.is_none(),
        "timed-out task must release its durable lease cleanly"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ephemeral_storage_rejects_submit_with_retryable_error_only_during_shutdown() {
    use crate::task::TaskSubmitError;
    use kxed_core::{CallFailure, FailureClass};

    let (mut manager, _store, _probe) =
        boot_plugin(Duration::from_secs(1), Duration::from_secs(5)).await;
    let service = manager.app_state().get::<TaskService>().unwrap();

    // 手工预排空可恢复，临时存储仍允许接收提交。
    service.begin_task_drain();
    assert!(
        service.submit(TimedTask { sleep_ms: 10 }).await.is_ok(),
        "recoverable manual drain must not reject submissions on ephemeral storage"
    );

    // 进入不可恢复停机后，无法交接的内存 SQLite 必须拒收并返回可重试错误。
    service.begin_shutdown_drain();
    let error = service
        .submit(TimedTask { sleep_ms: 10 })
        .await
        .expect_err("irrecoverable shutdown on in-memory SQLite must reject new submissions");
    assert_eq!(error, TaskSubmitError::Closed);
    assert_eq!(error.class(), FailureClass::NotExecuted);

    manager.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn durable_file_sqlite_continues_accepting_submit_during_shutdown_drain() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("tasks.sqlite");
    let config = SqlTaskStoreConfig {
        url: format!("sqlite://{}?mode=rwc", db_path.display()).into(),
        ..Default::default()
    };
    let settings = TaskSettings {
        control_timeout: Some(Duration::from_secs(1)),
        storage_poll_interval: Some(Duration::from_millis(50)),
        ..Default::default()
    };
    settings.validate_durable().unwrap();
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_secs(5));
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(DrainProbe::default())
        .unwrap();
    manager
        .register(TaskPlugin::new(settings).with_sql_storage(config))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().get::<TaskService>().unwrap();
    service.register_normal::<TimedTask>().unwrap();

    // 文件 SQLite 属于可交接的持久存储，不可恢复停机摘流期间照常接收提交。
    service.begin_shutdown_drain();
    assert!(
        service.submit(TimedTask { sleep_ms: 10 }).await.is_ok(),
        "durable file SQLite must keep accepting submissions during shutdown drain"
    );

    manager.shutdown().await.unwrap();
}
