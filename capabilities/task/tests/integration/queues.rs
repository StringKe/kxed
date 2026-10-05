use crate::support::{options, EchoTask};
use kxed_task::{
    InstanceTrigger, NormalTask, QueueSettings, TaskContext, TaskMode, TaskOutcome,
    TaskRegistrationError, TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Semaphore;

static RUNNING: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static RELEASE: Semaphore = Semaphore::const_new(0);

#[derive(Clone, Serialize, Deserialize)]
struct Report;

impl TaskSpec for Report {
    type Output = ();
    type Error = String;
    const KIND: u16 = 41_311;
    const IDENTITY: &'static str = "test.queues.report";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
    const QUEUE: &'static str = "reports";
}

impl NormalTask for Report {
    async fn run(self, _context: TaskContext) -> Result<(), String> {
        let running = RUNNING.fetch_add(1, Ordering::AcqRel) + 1;
        PEAK.fetch_max(running, Ordering::AcqRel);
        RELEASE.acquire().await.unwrap().forget();
        RUNNING.fetch_sub(1, Ordering::AcqRel);
        Ok(())
    }
}

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.running_concurrency = 4;
    settings.graph_per_root_in_flight = 4;
    settings.queues = vec![QueueSettings::new("reports", 1)];
    settings
}

/// 队列并发用满时同队列的就绪项留在原位，其他队列的 Task 照常使用空闲执行槽。
#[tokio::test]
async fn a_saturated_queue_holds_its_tasks_without_blocking_other_queues() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<Report>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let mut reports = Vec::new();
    for _ in 0..3 {
        let submitted = service.submit(Report, InstanceTrigger::Now, options(64));
        reports.push(submitted.await.unwrap());
    }
    let echo = service
        .submit(EchoTask(vec![7]), InstanceTrigger::Now, options(64))
        .await
        .unwrap();
    let echoed = tokio::time::timeout(Duration::from_secs(5), echo.result())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(echoed.as_ref(), &TaskOutcome::Succeeded(vec![7]));
    assert_eq!(RUNNING.load(Ordering::Acquire), 1);
    RELEASE.add_permits(reports.len());
    for report in &reports {
        let outcome = tokio::time::timeout(Duration::from_secs(5), report.result());
        assert_eq!(
            outcome.await.unwrap().unwrap().as_ref(),
            &TaskOutcome::Succeeded(())
        );
    }
    assert_eq!(PEAK.load(Ordering::Acquire), 1);
    service.shutdown().await.unwrap();
}

/// 声明了未配置队列的类型在注册时 fail-closed。
#[tokio::test]
async fn a_declaration_in_an_unconfigured_queue_is_rejected() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    assert_eq!(
        service.register_normal::<Report>(),
        Err(TaskRegistrationError::UnknownQueue { kind: Report::KIND })
    );
    service.shutdown().await.unwrap();
}
