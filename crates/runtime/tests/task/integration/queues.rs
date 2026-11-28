use crate::support::EchoTask;
use kxed_core::testing::PluginHarness;
use kxed_runtime::task::{
    NormalTask, QueueSettings, TaskCtx, TaskMode, TaskOutcome, TaskPlugin, TaskService,
    TaskServiceError, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Semaphore;

static RUNNING: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static RELEASE: Semaphore = Semaphore::const_new(0);

#[derive(Clone, Serialize, Deserialize)]
struct Report;

impl TaskSpec for Report {
    type Output = ();
    type Error = String;
    const KEY: u64 = 41_311;
    const NAME: &'static str = "test.queues.report";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
    const QUEUE: &'static str = "reports";
}

impl NormalTask for Report {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        let running = RUNNING.fetch_add(1, Ordering::AcqRel) + 1;
        PEAK.fetch_max(running, Ordering::AcqRel);
        RELEASE.acquire().await.unwrap().forget();
        RUNNING.fetch_sub(1, Ordering::AcqRel);
        Ok(())
    }
}

/// `reports` 没有出现在 `queues` 里：声明即存在，并发取 `queues_default_concurrency`。
fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.concurrency = 4;
    settings.map_per_root_in_flight = 4;
    settings.queues_default_concurrency = Some(1);
    settings
}

/// 队列并发用满时同队列的就绪项留在原位，其他队列的 Task 照常使用空闲执行槽。
#[tokio::test]
async fn a_declared_queue_runs_without_configuration_and_holds_its_bound() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<Report>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let mut reports = Vec::new();
    for _ in 0..3 {
        reports.push(service.submit(Report).await.unwrap());
    }
    let echo = service.submit(EchoTask(vec![7])).await.unwrap();
    let echoed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, echo.outcome())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(echoed.as_ref(), &TaskOutcome::Succeeded(vec![7]));
    assert_eq!(RUNNING.load(Ordering::Acquire), 1);
    RELEASE.add_permits(reports.len());
    for report in &reports {
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, report.outcome());
        assert_eq!(
            outcome.await.unwrap().unwrap().as_ref(),
            &TaskOutcome::Succeeded(())
        );
    }
    assert_eq!(PEAK.load(Ordering::Acquire), 1);
    service.shutdown().await.unwrap();
}

/// 配置了却没有任何 `#[task]` 声明用到的队列多半是拼错了名字：预检与启动给出同一条带名字的错误。
#[tokio::test]
async fn a_configured_queue_without_a_declaration_fails_closed() {
    let mut settings = TaskSettings::default();
    settings.queues = vec![QueueSettings::new("reprots", 1)];
    let plugin = TaskPlugin::new(settings.clone());
    let config = kxed_core::ConfigLoader::testing().load().unwrap();
    let probe = kxed_core::plugin::ProcessLocalProbe::new(config, Vec::new());
    let checked = kxed_core::plugin::Plugin::check_config(&plugin, &probe)
        .unwrap_err()
        .to_string();
    let booted = PluginHarness::new()
        .plugin(TaskPlugin::new(settings))
        .boot()
        .await
        .err()
        .unwrap();
    assert!(booted.is_configuration(), "{booted}");
    let booted = booted.to_string();
    let expected = TaskServiceError::UndeclaredQueue("reprots".to_owned()).to_string();
    assert!(checked.contains(&expected), "{checked}");
    assert!(booted.contains(&expected), "{booted}");
}
