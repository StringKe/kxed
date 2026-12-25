use super::FaultStore;
use crate::cron_service::{every_second, wait_occurrences};
use crate::graph_service::support::{Fold, Host as GraphHost, single_slot};
use crate::service_support::{Host, Probe, settings, settled, until};
use crate::support::DatabaseFixture;
use kxed_runtime::task::storage::{CronOccurrenceQuery, CronStore, TaskStore};
use kxed_runtime::task::{NormalTask, TaskCtx, TaskHandle, TaskMode, TaskOutcome, TaskSpec};
use sea_orm::ConnectionTrait;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// 同一任务声明的两种输入上限配置：上限收窄的进程将超出上限的已注册 Cron 模板视为无法解释。
#[derive(Clone, Serialize, Deserialize)]
struct Wide(String);

#[derive(Clone, Serialize, Deserialize)]
struct Narrow(String);

macro_rules! release {
    ($task:ty, $input:expr) => {
        impl TaskSpec for $task {
            type Output = ();
            type Error = String;
            const KEY: u64 = 44_330;
            const NAME: &'static str = "test.stored-input-limit";
            const VERSION: u32 = 1;
            const MODE: TaskMode = TaskMode::Normal;
            const MAX_ENCODED_INPUT_BYTES: usize = $input;
            const MAX_ENCODED_RESULT_BYTES: usize = 128;
        }

        impl NormalTask for $task {
            async fn run(self, _: &TaskCtx) -> Result<(), String> {
                Ok(())
            }
        }
    };
}

release!(Wide, 64);
release!(Narrow, 8);

#[tokio::test]
async fn an_uninterpretable_cron_schedule_is_skipped_without_stopping_the_others() {
    let fixture = DatabaseFixture::new().await;
    let mut disabled = settings();
    disabled.scheduling_enabled = false;
    let wide = Host::with_settings(Arc::new(fixture.store.clone()), 1, disabled).await;
    wide.service.register_normal::<Wide>().unwrap();
    let oversized = wide
        .service
        .schedule_cron(every_second(), Wide("x".repeat(16)))
        .await
        .unwrap()
        .id();
    wide.service.shutdown().await.unwrap();
    let narrow = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    narrow.service.register_normal::<Narrow>().unwrap();
    let healthy = narrow
        .service
        .schedule_cron(
            every_second(),
            Probe {
                wait: false,
                failures: 0,
            },
        )
        .await
        .unwrap();
    for occurrence in wait_occurrences(&healthy, 2).await.iter().take(2) {
        let outcome = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            settled(occurrence.handle()),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    }
    let incarnation = fixture
        .store
        .get_cron(oversized)
        .await
        .unwrap()
        .unwrap()
        .incarnation;
    let query = CronOccurrenceQuery {
        id: oversized,
        incarnation,
        after: None,
        limit: 32,
    };
    assert!(
        fixture
            .store
            .cron_occurrences(query)
            .await
            .unwrap()
            .is_empty()
    );
    let metrics = narrow.service.render_metrics();
    assert!(!metrics.contains("kxed_task_storage_error_total{operation=\"cron\"} 0\n"));
    healthy.cancel().await.unwrap();
    narrow.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_corrupt_cron_row_is_skipped_until_repaired_while_the_others_keep_firing() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let probe = |failures| Probe {
        wait: false,
        failures,
    };
    let healthy = host
        .service
        .schedule_cron(every_second(), probe(0))
        .await
        .unwrap();
    let victim = host
        .service
        .schedule_cron(every_second(), probe(1))
        .await
        .unwrap();
    let stored = fixture.store.get_cron(victim.id()).await.unwrap().unwrap();
    let fingerprint = |value: String| {
        Query::update()
            .table("kxed_cron_schedules")
            .value("fingerprint", value)
            .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
            .and_where(Expr::col("id").eq(victim.id().to_string()))
            .to_owned()
    };
    fixture
        .database
        .execute(&fingerprint("zz".into()))
        .await
        .unwrap();
    until(|| corrupt_count(&host.service.render_metrics()) >= 1).await;
    let query = CronOccurrenceQuery {
        id: victim.id(),
        incarnation: stored.incarnation,
        after: None,
        limit: 32,
    };
    let frozen = fixture.store.cron_occurrences(query).await.unwrap().len();
    let fired = wait_occurrences(&healthy, 1).await.len();
    wait_occurrences(&healthy, fired + 2).await;
    // 跳过期满一个存储租期后重扫仍报告损坏，计数继续增长。
    until(|| corrupt_count(&host.service.render_metrics()) >= 2).await;
    assert_eq!(
        fixture.store.cron_occurrences(query).await.unwrap().len(),
        frozen
    );
    assert!(
        host.service
            .render_metrics()
            .contains("kxed_task_storage_error_total{operation=\"cron\"} 0\n")
    );
    fixture
        .database
        .execute(&fingerprint(const_hex::encode(
            stored.admission.fingerprint,
        )))
        .await
        .unwrap();
    wait_occurrences(&victim, frozen + 1).await;
    victim.cancel().await.unwrap();
    healthy.cancel().await.unwrap();
    host.service.shutdown().await.unwrap();
}

fn corrupt_count(metrics: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix("kxed_task_cron_corrupt_total "))
        .and_then(|value| value.parse().ok())
        .unwrap()
}

#[tokio::test]
async fn a_normal_record_that_cannot_finish_holds_only_its_own_lease() {
    let (fixture, store, host) = corrupt_host().await;
    let task = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    retried_after_its_lease(&fixture, &store, &host, &task).await;
}

#[tokio::test]
async fn a_graph_root_that_cannot_finish_holds_only_its_own_lease() {
    let (fixture, store, host) = corrupt_host().await;
    let task = host
        .service
        .submit(Fold::new(0))
        .max_result(512)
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
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&other))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(task))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)));
    assert!(failed.elapsed() >= single_slot().storage_lease_duration / 2);
    assert_eq!(store.finish_calls.load(Ordering::Acquire), 3);
    assert!(
        host.service
            .render_metrics()
            .contains("kxed_task_storage_error_total{operation=\"record\"} 1\n")
    );
    host.service.shutdown().await.unwrap();
}
