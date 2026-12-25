use super::{FaultStore, untimed_host};
use crate::cron_service::{future_once, wait_occurrences};
use crate::service_support::{Host, Probe, settings, settled};
use crate::support::DatabaseFixture;
use kxed_runtime::task::storage::{CronStore, TaskStoreError};
use kxed_runtime::task::{CronOccurrenceCursor, CronScheduleError, TaskOutcome};
use std::sync::Arc;
use std::sync::atomic::Ordering;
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
    let queried = host.service.lookup_cron::<Probe>(id).await.unwrap();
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

#[tokio::test]
async fn a_transient_cron_scan_failure_retries_before_the_next_idle_poll() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    let poll = Duration::from_secs(3);
    config.storage_lease_duration = Duration::from_secs(30);
    config.storage_poll_interval = Some(poll);
    let retry_backoff = config.control_timeout();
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
    // 失败后的重扫间隔是 `control_timeout` 与轮询间隔取小（400ms 对 3s），从失败那一刻量起，不含库的耗时。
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
    store.lag_cron_clock_ms.store(3_600_000, Ordering::Release);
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
    let host = untimed_host(store.clone()).await;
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
    assert!(
        host.service
            .render_metrics()
            .contains("kxed_task_storage_error_total{operation=\"cron\"} 1")
    );
    host.service.shutdown().await.unwrap();
    let recovered = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    let queried = recovered
        .service
        .lookup_cron::<Probe>(schedule.id())
        .await
        .unwrap();
    let record = fixture.store.get_cron(queried.id()).await.unwrap().unwrap();
    assert_eq!(record.next_due_unix_ms, None);
    assert_eq!(
        queried
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len(),
        1
    );
    // 见证计划走同一条扫描与触发路径，它跑完时已确认那条 occurrence 若会重跑也已跑过。
    let witness = recovered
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
    let witnessed = wait_occurrences(&witness, 1).await;
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        settled(witnessed[0].handle()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(host.state.finished.load(Ordering::Acquire), 1);
    assert_eq!(recovered.state.attempts.lock().unwrap().len(), 1);
    recovered.service.shutdown().await.unwrap();
}
