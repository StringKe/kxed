use super::super::cron_service::{every_second, wait_occurrences};
use super::super::service_support::{Host, Probe, settings, settled, until};
use super::super::support::DatabaseFixture;
use super::{FaultStore, untimed_host};
use kxed_runtime::task::{TaskControlError, TaskOutcome, TaskService, TaskSubmitError};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

mod diagnostics;

pub(super) async fn first_rejection(service: &TaskService) -> TaskSubmitError {
    let rejection = async {
        loop {
            match service.submit(probe(false)).max_result(128).await {
                Ok(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                Err(error) => return error,
            }
        }
    };
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, rejection)
        .await
        .unwrap()
}

pub(super) fn probe(wait: bool) -> Probe {
    Probe { wait, failures: 0 }
}

/// 直接装配无 supervisor 时，dispatcher 停止后提交返回 `Closed`，以便调用方与可重试的 `Storage(Unavailable)` 区分。
#[tokio::test]
async fn direct_service_rejects_submissions_as_closed_after_the_dispatcher_stops() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    store.corrupt_claim.store(true, Ordering::Release);
    assert_eq!(
        first_rejection(&host.service).await,
        TaskSubmitError::Closed
    );
    assert_eq!(
        host.service.shutdown().await,
        Err(TaskControlError::OwnerUnavailable)
    );
}

/// dispatcher 因非暂时错误停止时放弃本机在途执行并并发交还租约，其他进程无需等待租期届满。
#[tokio::test]
async fn a_stopped_dispatcher_releases_the_leases_of_its_running_tasks_concurrently() {
    use kxed_runtime::task::storage::TaskStore;
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.slow_release_ms.store(200, Ordering::Release);
    let host = untimed_host(store.clone()).await;
    let mut tasks = Vec::new();
    for _ in 0..3 {
        tasks.push(
            host.service
                .submit(probe(true))
                .max_result(128)
                .await
                .unwrap(),
        );
    }
    until(|| host.state.attempts.lock().unwrap().len() == 3).await;
    store.corrupt_claim.store(true, Ordering::Release);
    assert_eq!(
        first_rejection(&host.service).await,
        TaskSubmitError::Closed
    );
    for task in &tasks {
        let record = fixture
            .store
            .inspect(task.id())
            .await
            .unwrap()
            .found()
            .unwrap();
        assert!(!record.status.is_terminal(), "{:?}", record.status);
        assert!(record.lease.is_none(), "the lease outlived the dispatcher");
    }
    assert!(store.max_releases_in_flight.load(Ordering::Acquire) > 1);
    assert_eq!(
        host.service.shutdown().await,
        Err(TaskControlError::OwnerUnavailable)
    );
}

/// 扫描损坏无法定位单条计划时，仅暂停本机 Cron 一个租期；普通领取照常推进，扫描恢复后 Cron 继续触发。
#[tokio::test]
async fn a_corrupt_cron_scan_pauses_cron_without_stopping_task_claims() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    store.corrupt_cron_scan.store(true, Ordering::Release);
    let healthy = "kxed_task_storage_error_total{operation=\"cron\"} 0\n";
    until(|| !host.service.render_metrics().contains(healthy)).await;
    let task = host
        .service
        .submit(probe(false))
        .max_result(128)
        .await
        .unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    let cron = host
        .service
        .schedule_cron(every_second(), probe(false))
        .await
        .unwrap();
    store.corrupt_cron_scan.store(false, Ordering::Release);
    assert!(!wait_occurrences(&cron, 1).await.is_empty());
    cron.cancel().await.unwrap();
    assert_eq!(host.service.shutdown().await, Ok(()));
}

/// 排在队头的单条损坏记录仅隔离自身：dispatcher 保持运行，后续任务照常执行，损坏行保持未领取。
#[tokio::test]
async fn a_corrupt_queued_row_is_isolated_while_later_tasks_still_run() {
    use kxed_runtime::task::TaskSpec;
    use kxed_runtime::task::storage::{StoredTaskType, TaskStore};
    use sea_orm::ConnectionTrait;
    use sea_orm::sea_query::{Expr, ExprTrait, Query};
    let fixture = DatabaseFixture::new().await;
    let mut corrupt = super::super::support::admission();
    corrupt.task_type = StoredTaskType {
        kind: Probe::KEY,
        name: Probe::NAME.into(),
        version: Probe::VERSION,
    };
    fixture.store.admit(corrupt.clone()).await.unwrap();
    let damage = Query::update()
        .table("kxed_task_records")
        .value("fingerprint", "not-hex")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(corrupt.id.to_string()))
        .to_owned();
    fixture.database.execute(&damage).await.unwrap();
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    for _ in 0..2 {
        let task = host
            .service
            .submit(probe(false))
            .max_result(128)
            .await
            .unwrap();
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    }
    let state = Query::select()
        .columns(["state", "owner"])
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(corrupt.id.to_string()))
        .to_owned();
    let row = fixture.database.query_one(&state).await.unwrap().unwrap();
    assert_eq!(row.try_get::<i64>("", "state").unwrap(), 1);
    assert_eq!(row.try_get::<Option<String>>("", "owner").unwrap(), None);
    assert_eq!(host.service.shutdown().await, Ok(()));
}

/// 自定义存储返回超过 `limit` 的行时，超出部分的租约立即释放，执行槽计数保持在容量内，全部任务最终各执行一次。
#[tokio::test]
async fn claim_rows_beyond_the_limit_are_released_instead_of_overfilling_the_lane() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut single = settings();
    single.concurrency = 1;
    single.map_per_root_in_flight = 1;
    let host = Host::with_settings(store.clone(), 1, single).await;
    let blocker = host
        .service
        .submit(probe(true))
        .max_result(128)
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    let mut queued = Vec::new();
    for _ in 0..3 {
        queued.push(
            host.service
                .submit(probe(false))
                .max_result(128)
                .await
                .unwrap(),
        );
    }
    store.claim_overshoot.store(2, Ordering::Release);
    host.state.gate.add_permits(1);
    for handle in std::iter::once(&blocker).chain(&queued) {
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(handle))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded((1, _))));
    }
    assert_eq!(host.state.attempts.lock().unwrap().len(), 4);
    assert!(
        !host
            .service
            .render_metrics()
            .contains("kxed_task_storage_error_total{operation=\"claim\"} 0\n")
    );
    assert_eq!(host.service.shutdown().await, Ok(()));
}
