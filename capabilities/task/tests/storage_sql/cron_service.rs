use super::service_support::{options, settings, settled, until, Host, Probe, UNTESTED_LEASE};
use super::support::{DatabaseFixture, UNTESTED_DEADLINE};
use chrono::{Datelike, Timelike};
use kxed_task::storage::{CronStore, TaskStore, TaskStoreError};
use kxed_task::{
    CronCancelOutcome, CronHandle, CronOccurrence, CronOccurrenceCursor, CronReadError,
    CronSchedule, RetryPolicy, TaskOrigin, TaskOutcome, TaskSpec,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

pub(super) fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * *").unwrap()
}

pub(super) async fn future_once(fixture: &DatabaseFixture) -> CronSchedule {
    let now = fixture.store.clock_unix_millis().await.unwrap();
    let at = chrono::DateTime::from_timestamp_millis((now / 1_000 + 2) * 1_000).unwrap();
    CronSchedule::parse(format!(
        "{} {} {} {} {} * {}",
        at.second(),
        at.minute(),
        at.hour(),
        at.day(),
        at.month(),
        at.year()
    ))
    .unwrap()
}

pub(super) async fn wait_occurrences<T: TaskSpec>(
    handle: &CronHandle<T>,
    count: usize,
) -> Vec<CronOccurrence<T>> {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            match handle.occurrences(CronOccurrenceCursor::Start, 32).await {
                Ok(records) if records.len() >= count => return records,
                Ok(_)
                | Err(CronReadError::Storage(
                    TaskStoreError::Unavailable | TaskStoreError::Overloaded,
                )) => {}
                Err(error) => panic!("{error:?}"),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn restarted_service_recovers_missed_occurrences_with_bounded_catch_up() {
    let fixture = DatabaseFixture::new().await;
    let mut disabled = settings();
    disabled.scheduling_enabled = false;
    let original = Host::with_settings(Arc::new(fixture.store.clone()), 1, disabled).await;
    let handle = original
        .service
        .schedule_cron(
            Probe {
                wait: false,
                failures: 0,
            },
            every_second(),
            options().with_timeout(Duration::from_secs(1)),
        )
        .await
        .unwrap();
    let first = fixture
        .store
        .get_cron(handle.id())
        .await
        .unwrap()
        .unwrap()
        .next_due_unix_millis
        .unwrap();
    original.service.shutdown().await.unwrap();
    let now = fixture.store.clock_unix_millis().await.unwrap();
    tokio::time::sleep(Duration::from_millis((first + 2_100 - now).max(0) as u64)).await;
    assert!(original.state.attempts.lock().unwrap().is_empty());
    let mut recovery = settings();
    recovery.cron_catch_up_limit = 1;
    recovery.cron_scan_limit = 1;
    let restarted = Host::with_settings(Arc::new(fixture.reconnect().await), 2, recovery).await;
    let recovered = restarted
        .service
        .lookup_schedule::<Probe>(handle.id())
        .await
        .unwrap();
    let records = wait_occurrences(&recovered, 3).await;
    recovered.cancel().await.unwrap();
    assert_eq!(
        records
            .iter()
            .take(3)
            .map(|item| item.occurrence_id().scheduled_unix_millis())
            .collect::<Vec<_>>(),
        vec![first, first + 1_000, first + 2_000]
    );
    for occurrence in records.iter().take(3) {
        let outcome = tokio::time::timeout(Duration::from_secs(5), settled(occurrence.handle()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 0)));
        assert!(restarted
            .state
            .origins
            .lock()
            .unwrap()
            .contains(&TaskOrigin::Cron(occurrence.occurrence_id())));
    }
    restarted.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn cross_instance_cancel_preserves_accepted_work_and_old_handles_cannot_cancel_a_rebuild() {
    let fixture = DatabaseFixture::new().await;
    // 租约与控制期限都不在被测范围内，两个实例并发写同一个库时一次 Cron 提交可能远超默认测试期限。
    let mut config = settings();
    config.storage_lease_duration = UNTESTED_LEASE;
    config.control_deadline = Some(UNTESTED_DEADLINE);
    let left = Host::with_settings(Arc::new(fixture.store.clone()), 1, config.clone()).await;
    let right = Host::with_settings(Arc::new(fixture.reconnect().await), 2, config).await;
    let old = left
        .service
        .schedule_cron(
            Probe {
                wait: true,
                failures: 0,
            },
            every_second(),
            options(),
        )
        .await
        .unwrap();
    let other = right
        .service
        .lookup_schedule::<Probe>(old.id())
        .await
        .unwrap();
    let duplicate = right
        .service
        .schedule_cron(
            Probe {
                wait: true,
                failures: 0,
            },
            every_second(),
            options(),
        )
        .await
        .unwrap();
    assert_eq!(old.id(), duplicate.id());
    let accepted = wait_occurrences(&old, 1).await;
    until(|| {
        !left.state.attempts.lock().unwrap().is_empty()
            || !right.state.attempts.lock().unwrap().is_empty()
    })
    .await;
    assert_eq!(other.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), accepted[0].handle().result())
            .await
            .is_err()
    );
    let rebuilt = left
        .service
        .schedule_cron(
            Probe {
                wait: true,
                failures: 0,
            },
            every_second(),
            options(),
        )
        .await
        .unwrap();
    assert_eq!(old.id(), rebuilt.id());
    assert_eq!(
        old.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled
    );
    let new_records = wait_occurrences(&rebuilt, 1).await;
    assert_ne!(new_records[0].task_id(), accepted[0].task_id());
    assert_eq!(
        rebuilt.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    left.state.gate.add_permits(16);
    right.state.gate.add_permits(16);
    for occurrence in accepted.iter().chain(&new_records) {
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(5), settled(occurrence.handle()))
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            TaskOutcome::Succeeded(_)
        ));
    }
    assert!(
        left.state.finished.load(Ordering::Acquire) + right.state.finished.load(Ordering::Acquire)
            >= 2
    );
    left.service.shutdown().await.unwrap();
    right.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn cron_retry_derives_its_idempotency_key_and_exhausted_schedules_remain_queryable() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let expression = future_once(&fixture).await;
    let retry = RetryPolicy::fixed(2, Duration::from_millis(30))
        .unwrap()
        .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
        .unwrap();
    let options = options().with_retry(retry);
    let schedule = host
        .service
        .schedule_cron(
            Probe {
                wait: false,
                failures: 1,
            },
            expression.clone(),
            options.clone(),
        )
        .await
        .unwrap();
    let occurrences = wait_occurrences(&schedule, 1).await;
    let result = tokio::time::timeout(Duration::from_secs(5), settled(occurrences[0].handle()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((1, 1)));
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0, 1]);
    let stored = fixture
        .store
        .get_cron(schedule.id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.next_due_unix_millis, None);
    assert!(!stored.cancelled);
    let repeated = host
        .service
        .schedule_cron(
            Probe {
                wait: false,
                failures: 1,
            },
            expression,
            options,
        )
        .await
        .unwrap();
    assert_eq!(repeated.id(), schedule.id());
    assert_eq!(
        fixture
            .store
            .cron_occurrences(kxed_task::storage::CronOccurrenceQuery {
                id: schedule.id(),
                incarnation: stored.incarnation,
                after: None,
                limit: 32
            })
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(fixture
        .store
        .get(occurrences[0].task_id())
        .await
        .unwrap()
        .unwrap()
        .status
        .is_terminal());
    host.service.shutdown().await.unwrap();
}
