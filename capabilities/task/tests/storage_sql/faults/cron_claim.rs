use super::FaultStore;
use crate::cron_upgrade::plant_pre_conversion;
use crate::service_support::{options, settings, Host, Probe};
use crate::support::DatabaseFixture;
use chrono::Datelike;
use kxed_task::storage::{CronStore, TaskStoreError};
use kxed_task::{CronHandle, CronSchedule, CronScheduleError};
use std::sync::atomic::Ordering;
use std::sync::Arc;

async fn host(store: Arc<FaultStore>) -> Host {
    let mut disabled = settings();
    disabled.scheduling_enabled = false;
    Host::with_settings(store, 1, disabled).await
}

async fn schedule(host: &Host, expression: &str) -> Result<CronHandle<Probe>, CronScheduleError> {
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let expression = CronSchedule::parse(expression).unwrap();
    host.service
        .schedule_cron(probe, expression, options())
        .await
}

/// 认领旧记录时取消已提交而重建失败，调用方得到待确认而不是「未写入」，按同一调用重试即可恢复计划。
#[tokio::test]
async fn a_claim_whose_rebuild_fails_reports_commit_unknown_and_a_retry_restores_the_schedule() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let legacy = plant_pre_conversion(&fixture, &host, "0 0 9 * * 1-5 *").await;
    store.fail_cron_registration.store(true, Ordering::Release);
    let error = schedule(&host, "0 9 * * 1-5").await.unwrap_err();
    let CronScheduleError::Storage(TaskStoreError::CronCommitUnknown(id)) = error else {
        panic!("{error:?}");
    };
    assert_eq!(id, legacy.admission.id);
    let retried = schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert_eq!(retried.id(), id);
    let record = fixture.store.get_cron(id).await.unwrap().unwrap();
    assert!(!record.cancelled);
    assert_ne!(record.incarnation, legacy.incarnation);
    let next =
        chrono::DateTime::from_timestamp_millis(record.next_due_unix_millis.unwrap()).unwrap();
    assert!(next.weekday().number_from_monday() <= 5);
    host.service.shutdown().await.unwrap();
}

/// 认领在取消旧代次之前读完数据库时钟，取消之后的时钟故障不能让计划停在已取消状态。
#[tokio::test]
async fn a_claim_reads_the_database_clock_before_cancelling_the_legacy_record() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let legacy = plant_pre_conversion(&fixture, &host, "0 0 9 * * 1-5 *").await;
    store
        .fail_clock_after_cron_cancel
        .store(true, Ordering::Release);
    let upgraded = schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert!(store.fail_cron_clock.swap(false, Ordering::AcqRel));
    let record = fixture
        .store
        .get_cron(upgraded.id())
        .await
        .unwrap()
        .unwrap();
    assert!(!record.cancelled);
    assert_ne!(record.incarnation, legacy.incarnation);
    host.service.shutdown().await.unwrap();
}
