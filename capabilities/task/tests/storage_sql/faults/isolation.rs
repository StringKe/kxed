use super::FaultStore;
use crate::cron_service::{every_second, wait_occurrences};
use crate::graph_service::support::{single_slot, Fold, Host as GraphHost};
use crate::service_support::{options, settings, settled, until, Host, Probe};
use crate::support::DatabaseFixture;
use kxed_task::storage::{CronOccurrenceQuery, CronStore, TaskStore};
use kxed_task::{
    InstanceTrigger, NormalTask, TaskContext, TaskFuture, TaskHandle, TaskMode, TaskOptions,
    TaskOutcome, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 同一声明的两个发布：新版本只收窄了输入上限，旧版本注册的 Cron 模板在新进程里无法解释。
#[derive(Clone, Serialize, Deserialize)]
struct Released(String);

#[derive(Clone, Serialize, Deserialize)]
struct Upgraded(String);

macro_rules! release {
    ($task:ty, $input:expr) => {
        impl TaskSpec for $task {
            type Output = ();
            type Error = String;
            const KIND: u16 = 44_330;
            const IDENTITY: &'static str = "test.stored-upgrade";
            const VERSION: u32 = 1;
            const MODE: TaskMode = TaskMode::Normal;
            const MAX_ENCODED_INPUT_BYTES: usize = $input;
            const MAX_ENCODED_RESULT_BYTES: usize = 128;
        }

        impl NormalTask for $task {
            fn run(self, _: TaskContext) -> TaskFuture<'static, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
        }
    };
}

release!(Released, 64);
release!(Upgraded, 8);

#[tokio::test]
async fn an_uninterpretable_cron_schedule_is_skipped_without_stopping_the_others() {
    let fixture = DatabaseFixture::new().await;
    let mut disabled = settings();
    disabled.scheduling_enabled = false;
    let released = Host::with_settings(Arc::new(fixture.store.clone()), 1, disabled).await;
    released.service.register_normal::<Released>().unwrap();
    let stale = released
        .service
        .schedule_cron(Released("x".repeat(16)), every_second(), options())
        .await
        .unwrap()
        .id();
    released.service.shutdown().await.unwrap();
    let upgraded = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    upgraded.service.register_normal::<Upgraded>().unwrap();
    let healthy = upgraded
        .service
        .schedule_cron(
            Probe {
                wait: false,
                failures: 0,
            },
            every_second(),
            options(),
        )
        .await
        .unwrap();
    for occurrence in wait_occurrences(&healthy, 2).await.iter().take(2) {
        let outcome = tokio::time::timeout(Duration::from_secs(5), settled(occurrence.handle()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    }
    let incarnation = fixture
        .store
        .get_cron(stale)
        .await
        .unwrap()
        .unwrap()
        .incarnation;
    let query = CronOccurrenceQuery {
        id: stale,
        incarnation,
        after: None,
        limit: 32,
    };
    assert!(fixture
        .store
        .cron_occurrences(query)
        .await
        .unwrap()
        .is_empty());
    let metrics = upgraded.service.render_metrics();
    assert!(!metrics.contains("kxed_task_storage_errors_total{operation=\"cron\"} 0\n"));
    healthy.cancel().await.unwrap();
    upgraded.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_normal_record_that_cannot_finish_holds_only_its_own_lease() {
    let (fixture, store, host) = corrupt_host().await;
    let task = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    retried_after_its_lease(&fixture, &store, &host, &task).await;
}

#[tokio::test]
async fn a_graph_root_that_cannot_finish_holds_only_its_own_lease() {
    let (fixture, store, host) = corrupt_host().await;
    let task = host
        .service
        .submit(
            Fold::new(0),
            InstanceTrigger::Now,
            TaskOptions::new(512).unwrap(),
        )
        .await
        .unwrap();
    retried_after_its_lease(&fixture, &store, &host, &task).await;
}

async fn corrupt_host() -> (DatabaseFixture, Arc<FaultStore>, GraphHost) {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.corrupt_finish.store(true, Ordering::Release);
    let host = GraphHost::new(store.clone(), 1, single_slot()).await;
    (fixture, store, host)
}

/// 首次 finish 返回 `CorruptRecord` 后执行器继续服务其他任务；这条记录的租约留到期满，此后只重试一次就完成。
async fn retried_after_its_lease<T: TaskSpec>(
    fixture: &DatabaseFixture,
    store: &FaultStore,
    host: &GraphHost,
    task: &TaskHandle<T>,
) {
    until(|| store.finish_calls.load(Ordering::Acquire) == 1).await;
    let failed = Instant::now();
    store.corrupt_finish.store(false, Ordering::Release);
    let held = fixture.store.get(task.id()).await.unwrap().unwrap();
    assert!(!held.status.is_terminal());
    assert!(held.lease.is_some());
    let other = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), settled(&other))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    let outcome = tokio::time::timeout(Duration::from_secs(10), settled(task))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)));
    assert!(failed.elapsed() >= single_slot().storage_lease_duration / 2);
    assert_eq!(store.finish_calls.load(Ordering::Acquire), 3);
    assert!(host
        .service
        .render_metrics()
        .contains("kxed_task_storage_errors_total{operation=\"record\"} 1\n"));
    host.service.shutdown().await.unwrap();
}
