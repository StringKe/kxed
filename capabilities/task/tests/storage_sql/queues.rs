use super::service_support::{options, settings, settled, STORAGE_SETTLE};
use super::support::DatabaseFixture;
use kxed_core::plugin::PluginManager;
use kxed_task::{
    InstanceTrigger, NormalTask, QueueSettings, TaskContext, TaskMode, TaskOutcome, TaskService,
    TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Semaphore;

struct Counters {
    running: AtomicUsize,
    peak: AtomicUsize,
    reports: AtomicUsize,
    release: Semaphore,
}

impl Default for Counters {
    fn default() -> Self {
        Self {
            running: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            reports: AtomicUsize::new(0),
            release: Semaphore::new(0),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Report;

impl TaskSpec for Report {
    type Output = ();
    type Error = String;
    const KIND: u16 = 44_411;
    const IDENTITY: &'static str = "test.storage-queues.report";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const QUEUE: &'static str = "reports";
}

impl NormalTask for Report {
    async fn run(self, context: TaskContext) -> Result<(), String> {
        let counters = context.app().state::<Counters>().expect("counters");
        counters.reports.fetch_add(1, Ordering::AcqRel);
        let running = counters.running.fetch_add(1, Ordering::AcqRel) + 1;
        counters.peak.fetch_max(running, Ordering::AcqRel);
        counters.release.acquire().await.unwrap().forget();
        counters.running.fetch_sub(1, Ordering::AcqRel);
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Plain;

impl TaskSpec for Plain {
    type Output = ();
    type Error = String;
    const KIND: u16 = 44_412;
    const IDENTITY: &'static str = "test.storage-queues.plain";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Plain {
    async fn run(self, _context: TaskContext) -> Result<(), String> {
        Ok(())
    }
}

async fn host(
    fixture: &DatabaseFixture,
    reports: QueueSettings,
) -> (TaskService, Arc<Counters>, PluginManager) {
    let mut manager = PluginManager::new();
    let counters = manager.provide(Counters::default()).unwrap();
    let mut settings = settings();
    settings.queues = vec![reports];
    let store = Arc::new(fixture.store.clone());
    let service = TaskService::with_storage(settings, manager.app_state(), store)
        .await
        .unwrap();
    service.register_normal::<Report>().unwrap();
    service.register_normal::<Plain>().unwrap();
    (service, counters, manager)
}

/// 每个队列一条领取 lane：`reports` 并发 1 时同时只领一条，`default` 队列不受它的积压影响；
/// `consume = false` 的进程不从存储领取这个队列，仍领取其他队列。
#[tokio::test]
async fn queue_lanes_bound_claims_and_skip_queues_the_process_does_not_consume() {
    let fixture = DatabaseFixture::new().await;
    let (consumer, consumed, _consumer) = host(&fixture, QueueSettings::new("reports", 1)).await;
    let skipped = QueueSettings::new("reports", 1).with_consume(false);
    let (bystander, idle, _bystander) = host(&fixture, skipped).await;
    let mut reports = Vec::new();
    for _ in 0..3 {
        let submitted = consumer.submit(Report, InstanceTrigger::Now, options());
        reports.push(submitted.await.unwrap());
    }
    for _ in 0..2 {
        let plain = bystander.submit(Plain, InstanceTrigger::Now, options());
        let plain = plain.await.unwrap();
        let outcome = tokio::time::timeout(STORAGE_SETTLE, settled(&plain)).await;
        assert_eq!(
            outcome.unwrap().unwrap().as_ref(),
            &TaskOutcome::Succeeded(())
        );
    }
    assert_eq!(consumed.running.load(Ordering::Acquire), 1);
    consumed.release.add_permits(reports.len());
    for report in &reports {
        let outcome = tokio::time::timeout(STORAGE_SETTLE, settled(report)).await;
        assert_eq!(
            outcome.unwrap().unwrap().as_ref(),
            &TaskOutcome::Succeeded(())
        );
    }
    assert_eq!(consumed.peak.load(Ordering::Acquire), 1);
    assert_eq!(consumed.reports.load(Ordering::Acquire), 3);
    assert_eq!(idle.reports.load(Ordering::Acquire), 0);
    consumer.shutdown().await.unwrap();
    bystander.shutdown().await.unwrap();
}
