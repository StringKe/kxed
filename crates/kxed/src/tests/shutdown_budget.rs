//! 验证 `server.shutdown.timeout` 真正注入 `PluginManager`，以及 `server.shutdown.task_drain` 在应用停机路径生效。

use crate::plugin::{Plugin, PluginResult, PluginStop};
use kxed_core::AppCtxAccess;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::{NormalTask, TaskCtx, TaskMode, TaskService, TaskSpec};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

const SHORT_SHUTDOWN_UPPER_BOUND: Duration = Duration::from_secs(4);
const SHORT_TASK_DRAIN_UPPER_BOUND: Duration = Duration::from_secs(2);

fn config(overrides: &[(&str, &str)]) -> kxed_core::ConfigLoader {
    let mut loader = crate::server::RuntimeConfig::ephemeral().expect("ephemeral config");
    for (key, value) in overrides {
        loader = loader.with_override(key, value).expect("override");
    }
    loader
}

struct BudgetProbePlugin {
    observed: Arc<Mutex<Option<(Duration, Duration)>>>,
}

impl Plugin for BudgetProbePlugin {
    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        *self.observed.lock().unwrap() = Some((ctx.total_budget(), ctx.remaining()));
        Ok(())
    }
}

#[derive(Default)]
struct TaskProbe {
    entered: Notify,
    completed: AtomicBool,
    dropped: AtomicBool,
}

struct DropFlag(Arc<TaskProbe>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.dropped.store(true, Ordering::Release);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DrainWindowTask {
    sleep_ms: u64,
}

impl TaskSpec for DrainWindowTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 64_912;
    const NAME: &'static str = "kxed.tests.shutdown_budget.task";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for DrainWindowTask {
    async fn run(self, ctx: &TaskCtx) -> Result<(), String> {
        let probe = ctx
            .state::<TaskProbe>()
            .expect("TaskProbe state must be provided");
        let _flag = DropFlag(probe.clone());
        probe.entered.notify_one();
        tokio::time::sleep(Duration::from_millis(self.sleep_ms)).await;
        probe.completed.store(true, Ordering::Release);
        Ok(())
    }
}

/// 短 `server.shutdown.timeout` 会截断更长的 `http_drain` 并按预算上限退出，不卡满 10s 或 12s。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn short_shutdown_timeout_truncates_longer_http_drain_and_exits() {
    let entered = Arc::new(Notify::new());
    let route_entered = entered.clone();
    let running = crate::App::new()
        .config(config(&[
            ("server.shutdown.timeout", "1s"),
            ("server.shutdown.http_drain", "10s"),
        ]))
        .http_router(kxed_core::http::Router::new().route(
            "/hang",
            kxed_core::http::get(move || {
                let entered = route_entered.clone();
                async move {
                    entered.notify_one();
                    std::future::pending::<&'static str>().await
                }
            }),
        ))
        .start()
        .await
        .expect("start");
    let url = format!("http://{}/hang", running.http_addr());
    let request = tokio::spawn(async move {
        let _ = reqwest::Client::new().get(url).send().await;
    });
    tokio::time::timeout(EVENT_LIMIT, entered.notified())
        .await
        .expect("request entered /hang");

    let start = Instant::now();
    let _ = running.shutdown().await;
    let elapsed = start.elapsed();
    request.abort();

    assert!(
        elapsed < SHORT_SHUTDOWN_UPPER_BOUND,
        "1s shutdown.timeout must truncate 10s http_drain, took {elapsed:?}"
    );
}

/// 长 `server.shutdown.timeout` 完整透传给 `PluginManager`，不被默认 12s 截断。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn long_shutdown_timeout_reaches_plugin_manager_beyond_default_12s() {
    let observed = Arc::new(Mutex::new(None));
    let running = crate::App::new()
        .config(config(&[("server.shutdown.timeout", "30s")]))
        .plugin(BudgetProbePlugin {
            observed: observed.clone(),
        })
        .start()
        .await
        .expect("start");

    running.shutdown().await.expect("shutdown");

    let (total, remaining) = observed
        .lock()
        .unwrap()
        .expect("probe plugin drain must run");
    assert_eq!(total, Duration::from_secs(30));
    assert!(
        remaining > crate::plugin::PLUGIN_SHUTDOWN_DEADLINE,
        "remaining budget {remaining:?} must exceed default 12s deadline"
    );
}

/// 调大 `server.shutdown.task_drain` 后，耗时超过默认 3s 的后台任务能在窗口内自然完成而不被取消。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn configured_task_drain_allows_in_flight_task_past_default_3s_to_finish() {
    let running = crate::App::new()
        .config(config(&[
            ("server.shutdown.timeout", "12s"),
            ("server.shutdown.task_drain", "6s"),
        ]))
        .provide(TaskProbe::default())
        .start()
        .await
        .expect("start");
    let probe = running.app().state::<TaskProbe>().expect("TaskProbe state");
    let service = running
        .app()
        .state::<TaskService>()
        .expect("TaskService state");
    service
        .register_normal::<DrainWindowTask>()
        .expect("register task");
    let _handle = service
        .submit(DrainWindowTask { sleep_ms: 3_300 })
        .await
        .expect("submit");
    tokio::time::timeout(EVENT_LIMIT, probe.entered.notified())
        .await
        .expect("task entered");

    running.shutdown().await.expect("shutdown");

    assert!(
        probe.completed.load(Ordering::Acquire),
        "task taking 3.3s must finish inside 6s server.shutdown.task_drain"
    );
}

/// 调短 `server.shutdown.task_drain` 后，超时未完成的后台任务按窗口取消并及时退出。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn short_task_drain_cancels_in_flight_task_promptly() {
    let running = crate::App::new()
        .config(config(&[
            ("server.shutdown.timeout", "5s"),
            ("server.shutdown.task_drain", "200ms"),
        ]))
        .provide(TaskProbe::default())
        .start()
        .await
        .expect("start");
    let probe = running.app().state::<TaskProbe>().expect("TaskProbe state");
    let service = running
        .app()
        .state::<TaskService>()
        .expect("TaskService state");
    service
        .register_normal::<DrainWindowTask>()
        .expect("register task");
    let _handle = service
        .submit(DrainWindowTask { sleep_ms: 30_000 })
        .await
        .expect("submit");
    tokio::time::timeout(EVENT_LIMIT, probe.entered.notified())
        .await
        .expect("task entered");

    let start = Instant::now();
    running.shutdown().await.expect("shutdown");
    let elapsed = start.elapsed();

    assert!(
        elapsed < SHORT_TASK_DRAIN_UPPER_BOUND,
        "200ms task_drain must cancel promptly instead of waiting 3s, took {elapsed:?}"
    );
    assert!(!probe.completed.load(Ordering::Acquire));
    assert!(probe.dropped.load(Ordering::Acquire));
}
