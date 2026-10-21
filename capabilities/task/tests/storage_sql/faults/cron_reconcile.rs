use super::FaultStore;
use crate::service_support::{settings, until_async, Host, Probe, UNTESTED_LEASE};
use crate::support::{DatabaseFixture, UNTESTED_DEADLINE};
use kxed_task::storage::TaskStoreError;
use kxed_task::{CronControlError, CronSchedule, CronScheduleId};
use std::sync::atomic::Ordering;

async fn two_app_crons(host: &Host) -> Vec<CronScheduleId> {
    let mut declared = Vec::new();
    for name in ["first", "second"] {
        let handle = host
            .service
            .declare_app_cron(
                name,
                CronSchedule::parse("0 0 * * * * *").unwrap(),
                Probe {
                    wait: false,
                    failures: 0,
                },
                1,
            )
            .await
            .unwrap();
        declared.push(handle.id());
    }
    declared
}

async fn remaining(host: &Host) -> Vec<CronScheduleId> {
    host.service
        .cron_schedules::<Probe>(None, 256)
        .await
        .unwrap()
        .into_iter()
        .map(|schedule| schedule.id)
        .collect()
}

fn counter(host: &Host, name: &str) -> String {
    let metrics = host.service.render_metrics();
    let prefix = format!("{name} ");
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .unwrap_or_else(|| panic!("{name} is missing from {metrics}"))
        .to_owned()
}

/// 启动对账在中途取消失败时，错误里带回已经取消的计划，启动 warn 据此列出它们。
#[tokio::test]
async fn a_failed_reconciliation_reports_the_schedules_it_already_cancelled() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    config.storage_lease_duration = UNTESTED_LEASE;
    config.control_timeout = Some(UNTESTED_DEADLINE);
    let host = Host::with_settings(store.clone(), 1, config).await;
    let declared = two_app_crons(&host).await;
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
    let remaining = remaining(&host).await;
    assert_eq!(remaining.len(), 1);
    assert!(!remaining.contains(&failure.retired[0]));
    host.service.shutdown().await.unwrap();
}

/// 瞬时存储错误在有界重试内恢复时，启动对账照常取消全部不再声明的计划，不计失败。
#[tokio::test]
async fn reconciliation_retries_transient_cancel_failures_before_giving_up() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    two_app_crons(&host).await;
    store.fail_cron_cancels.store(2, Ordering::Release);
    host.service.reconcile_app_crons(Vec::new(), 1).await;
    assert_eq!(store.fail_cron_cancels.load(Ordering::Acquire), 0);
    assert!(remaining(&host).await.is_empty());
    assert_eq!(
        counter(&host, "kxed_task_cron_reconcile_failure_total"),
        "0"
    );
    assert_eq!(counter(&host, "kxed_task_cron_reconcile_retire_total"), "2");
    host.service.shutdown().await.unwrap();
}

/// 有界重试仍失败时计一次失败、不阻塞启动，存储恢复后由后台重试完成对账。
#[tokio::test]
async fn reconciliation_that_keeps_failing_is_counted_and_finished_in_the_background() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    two_app_crons(&host).await;
    store
        .cron_cancels_before_failure
        .store(0, Ordering::Release);
    host.service.reconcile_app_crons(Vec::new(), 1).await;
    assert_eq!(
        counter(&host, "kxed_task_cron_reconcile_failure_total"),
        "1"
    );
    assert_eq!(remaining(&host).await.len(), 2);
    store
        .cron_cancels_before_failure
        .store(usize::MAX, Ordering::Release);
    until_async(async || remaining(&host).await.is_empty()).await;
    assert_eq!(counter(&host, "kxed_task_cron_reconcile_retire_total"), "2");
    host.service.shutdown().await.unwrap();
}
