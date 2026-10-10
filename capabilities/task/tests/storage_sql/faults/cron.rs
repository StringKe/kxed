use super::FaultStore;
use crate::cron_service::{future_once, wait_occurrences};
use crate::service_support::{settings, settled, Host, Probe};
use crate::support::DatabaseFixture;
use kxed_task::storage::{CronStore, TaskStoreError};
use kxed_task::{
    CronControlError, CronOccurrenceCursor, CronSchedule, CronScheduleError, TaskOutcome,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn unknown_registration_reply_is_queryable_and_repeated_registration_is_idempotent() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store
        .lose_cron_registration_reply
        .store(true, Ordering::Release);
    let host = Host::new(store, 1).await;
    let expression = future_once(&fixture).await;
    let error = host
        .service
        .schedule_cron(
            expression.clone(),
            Probe {
                wait: false,
                failures: 0,
            },
        )
        .await
        .unwrap_err();
    let CronScheduleError::Storage(TaskStoreError::CronCommitUnknown(id)) = error else {
        panic!("{error:?}");
    };
    let queried = host.service.lookup_schedule::<Probe>(id).await.unwrap();
    let repeated = host
        .service
        .schedule_cron(
            expression,
            Probe {
                wait: false,
                failures: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(queried.id(), repeated.id());
    let records = wait_occurrences(&queried, 1).await;
    assert_eq!(
        tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            settled(records[0].handle())
        )
        .await
        .unwrap()
        .unwrap()
        .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    assert_eq!(host.state.finished.load(Ordering::Acquire), 1);
    assert_eq!(
        repeated
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len(),
        1
    );
    host.service.shutdown().await.unwrap();
}

/// 启动对账在中途取消失败时，错误里带回已经取消的计划，启动 warn 据此列出它们。
#[tokio::test]
async fn a_failed_reconciliation_reports_the_schedules_it_already_cancelled() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    let hourly = || CronSchedule::parse("0 0 * * * * *").unwrap();
    let probe = || Probe {
        wait: false,
        failures: 0,
    };
    let mut declared = Vec::new();
    for name in ["first", "second"] {
        let handle = host
            .service
            .declare_app_cron(name, hourly(), probe(), 1)
            .await
            .unwrap();
        declared.push(handle.id());
    }
    store
        .cron_cancels_before_failure
        .store(1, Ordering::Release);
    let failure = host
        .service
        .retire_undeclared_app_crons(&[], 1)
        .await
        .unwrap_err();
    assert!(
        matches!(
            failure.error,
            CronControlError::Storage(TaskStoreError::Unavailable)
        ),
        "{:?}",
        failure.error
    );
    assert_eq!(failure.retired.len(), 1);
    assert!(declared.contains(&failure.retired[0]));
    let remaining: Vec<_> = host
        .service
        .cron_schedules::<Probe>(None, 256)
        .await
        .unwrap()
        .into_iter()
        .map(|schedule| schedule.id)
        .collect();
    assert_eq!(remaining.len(), 1);
    assert!(!remaining.contains(&failure.retired[0]));
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_transient_cron_scan_failure_retries_before_the_next_idle_poll() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    let poll = Duration::from_secs(3);
    config.storage_lease_duration = Duration::from_secs(30);
    config.storage_poll_interval = Some(poll);
    let retry_backoff = config.control_deadline();
    let host = Host::with_settings(store.clone(), 1, config).await;
    let schedule = host
        .service
        .schedule_cron(
            future_once(&fixture).await,
            Probe {
                wait: false,
                failures: 0,
            },
        )
        .await
        .unwrap();
    // 失败后的重扫间隔是 `control_deadline` 与轮询间隔取小（400ms 对 3s），从失败那一刻量起，不含库的耗时。
    store.fail_cron_scans.store(1, Ordering::Release);
    wait_occurrences(&schedule, 1).await;
    assert_eq!(store.fail_cron_scans.load(Ordering::Acquire), 0);
    let (Some(failed), Some(rescanned)) = *store.cron_scan_retry.lock().unwrap() else {
        panic!("the occurrence ran without a failed scan followed by a rescan");
    };
    assert!(
        rescanned - failed < kxed_core::testing::geometric_midpoint(retry_backoff, poll),
        "暂时性 cron 扫描失败后必须短退避重试，实际 {:?}",
        rescanned - failed
    );
    host.service.shutdown().await.unwrap();
}

/// 数据库时钟落后执行端超过 `timeout` 时，occurrence 仍有完整的 `timeout`，不会一开始就超时。
#[tokio::test]
async fn occurrence_timeout_is_not_shortened_by_a_lagging_database_clock() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    let schedule = host
        .service
        .schedule_cron(
            future_once(&fixture).await,
            Probe {
                wait: false,
                failures: 0,
            },
        )
        .await
        .unwrap();
    store
        .lag_cron_clock_millis
        .store(3_600_000, Ordering::Release);
    let records = wait_occurrences(&schedule, 1).await;
    assert_eq!(
        tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            settled(records[0].handle())
        )
        .await
        .unwrap()
        .unwrap()
        .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    host.service.shutdown().await.unwrap();
}

/// 同一页里排在前面的计划持续瞬时失败时，其后的计划仍按时触发。
#[tokio::test]
async fn a_failing_schedule_does_not_starve_the_rest_of_its_scan_page() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store
        .fail_first_cron_schedule
        .store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let expression = future_once(&fixture).await;
    let mut schedules = Vec::new();
    for failures in [0, 1] {
        let probe = Probe {
            wait: false,
            failures,
        };
        let schedule = host
            .service
            .schedule_cron(expression.clone(), probe)
            .await
            .unwrap();
        schedules.push(schedule);
    }
    crate::service_support::until(|| store.failing_cron.lock().unwrap().is_some()).await;
    let failing = store.failing_cron.lock().unwrap().unwrap();
    let healthy = schedules
        .iter()
        .find(|schedule| schedule.id() != failing)
        .unwrap();
    wait_occurrences(healthy, 1).await;
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn lost_occurrence_commit_reply_does_not_repeat_work_after_restart() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_cron_advance_reply.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let schedule = host
        .service
        .schedule_cron(
            future_once(&fixture).await,
            Probe {
                wait: false,
                failures: 0,
            },
        )
        .await
        .unwrap();
    let records = wait_occurrences(&schedule, 1).await;
    assert_eq!(
        tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            settled(records[0].handle())
        )
        .await
        .unwrap()
        .unwrap()
        .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    assert!(!store.lose_cron_advance_reply.load(Ordering::Acquire));
    assert!(host
        .service
        .render_metrics()
        .contains("kxed_task_storage_errors_total{operation=\"cron\"} 1"));
    host.service.shutdown().await.unwrap();
    let recovered = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    let queried = recovered
        .service
        .lookup_schedule::<Probe>(schedule.id())
        .await
        .unwrap();
    let record = fixture.store.get_cron(queried.id()).await.unwrap().unwrap();
    assert_eq!(record.next_due_unix_millis, None);
    assert_eq!(
        queried
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len(),
        1
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(host.state.finished.load(Ordering::Acquire), 1);
    assert!(recovered.state.attempts.lock().unwrap().is_empty());
    recovered.service.shutdown().await.unwrap();
}
