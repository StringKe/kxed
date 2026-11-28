use super::service_support::{settings, settled, Host, Probe, STORAGE_SETTLE, UNTESTED_LEASE};
use super::support::DatabaseFixture;
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{
    CancelOutcome, CronLookupError, CronReadError, CronSchedule, CronTriggerError, DeadCensus,
    NormalTask, TaskCtx, TaskLookupError, TaskMode, TaskOrigin, TaskOutcome, TaskService, TaskSpec,
    TaskStatus,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Serialize, Deserialize)]
struct Declined;

impl TaskSpec for Declined {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_461;
    const NAME: &'static str = "test.operations.declined";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;
}

impl NormalTask for Declined {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Err("declined".to_owned())
    }
}

async fn dead_service(store: Arc<dyn TaskStore>) -> TaskService {
    let service = TaskService::with_storage(settings(), Default::default(), store)
        .await
        .unwrap();
    service.register_normal::<Declined>().unwrap();
    service
}

/// 只凭 id 读与取消：命令行拿不到 Task 类型，结论与类型化 handle 相同。
#[tokio::test]
async fn stored_tasks_are_read_and_cancelled_by_id_without_their_type() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let handle = host
        .service
        .submit(probe)
        .after(UNTESTED_LEASE)
        .await
        .unwrap();
    let info = host.service.inspect_any(handle.id()).await.unwrap();
    assert_eq!(
        (info.id, info.name.as_str(), info.version, info.status),
        (handle.id(), Probe::NAME, 1, TaskStatus::Scheduled)
    );
    assert_eq!(info.failure, None);
    let text = handle.id().to_string();
    assert_eq!(
        host.service.cancel_any(&text).await.unwrap(),
        CancelOutcome::Cancelled
    );
    assert_eq!(handle.status().await.unwrap(), TaskStatus::Cancelled);
    assert_eq!(
        host.service.cancel_any(handle.id()).await.unwrap(),
        CancelOutcome::Cancelled,
        "cancelling twice is idempotent"
    );
    let absent = kxed_runtime::task::TaskId::from_bytes([0x5a; 16]);
    assert_eq!(
        host.service.inspect_any(absent).await.unwrap_err(),
        TaskLookupError::NotFound
    );
    host.service.shutdown().await.unwrap();
}

/// 按声明的死信计数随清理减少；只凭 id 读死信时带出失败原因。
#[tokio::test]
async fn dead_census_counts_per_declaration_and_follows_purges() {
    let fixture = DatabaseFixture::new().await;
    let service = dead_service(Arc::new(fixture.store.clone())).await;
    let first = service.submit(Declined).await.unwrap();
    let second = service.submit(Declined).await.unwrap();
    for handle in [&first, &second] {
        tokio::time::timeout(STORAGE_SETTLE, settled(handle))
            .await
            .unwrap()
            .unwrap();
    }
    assert_eq!(
        service.dead_census().await.unwrap(),
        vec![DeadCensus {
            name: Declined::NAME.to_owned(),
            dead: 2
        }]
    );
    let shown = service.inspect_any(first.id()).await.unwrap();
    assert_eq!(shown.status, TaskStatus::Dead);
    assert!(shown.failure.is_some(), "{shown:?}");

    assert_eq!(service.purge_dead([first.id()]).await.unwrap(), 1);
    assert_eq!(
        service.dead_census().await.unwrap(),
        vec![DeadCensus {
            name: Declined::NAME.to_owned(),
            dead: 1
        }]
    );
    service.shutdown().await.unwrap();
}

/// 立即触发按模板接纳一条普通 Task，由执行面照常运行；计划的下次触发时刻不变。
#[tokio::test]
async fn an_immediate_cron_trigger_runs_the_template_without_moving_the_schedule() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let yearly = CronSchedule::parse("0 0 0 1 1 * 2099").unwrap();
    let schedule = host.service.schedule_cron(yearly, probe).await.unwrap();
    let listed = host
        .service
        .cron_schedules_by_name(Probe::NAME, None, 16)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, schedule.id());
    assert!(listed[0].next_due.is_some());

    let task = host.service.trigger_cron(schedule.id()).await.unwrap();
    let handle = host.service.lookup_task::<Probe>(task).await.unwrap();
    let outcome = tokio::time::timeout(STORAGE_SETTLE, settled(&handle))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    let origins = host.state.origins.lock().unwrap().clone();
    assert!(matches!(origins.as_slice(), [TaskOrigin::Instance(_)]));
    let again = host
        .service
        .cron_schedules_by_name(Probe::NAME, None, 16)
        .await
        .unwrap();
    assert_eq!(again[0].next_due, listed[0].next_due);

    assert_eq!(
        host.service
            .cron_schedules_by_name("test.renamed", None, 16)
            .await,
        Err(CronReadError::UnknownTask("test.renamed".to_owned()))
    );
    schedule.cancel().await.unwrap();
    assert_eq!(
        host.service.trigger_cron(schedule.id()).await,
        Err(CronTriggerError::Lookup(CronLookupError::NotFound))
    );
    host.service.shutdown().await.unwrap();
}
