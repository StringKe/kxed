use super::service_support::{
    EVENT_LIMIT, Host, Probe, STORAGE_SETTLE, UNTESTED_LEASE, settings, settled, until, until_async,
};
use super::support::{DatabaseFixture, UNTESTED_DEADLINE};
use jiff::{Timestamp, ZonedDateTime};
use kxed_runtime::task::storage::{CronStore, TaskStoreError};
use kxed_runtime::task::{
    CronCancelOutcome, CronControlError, CronHandle, CronOccurrence, CronOccurrenceCursor,
    CronReadError, CronSchedule, CronScheduleError, TaskOrigin, TaskOutcome, TaskService, TaskSpec,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

mod retry;

pub(super) fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * *").unwrap()
}

pub(super) async fn future_once(fixture: &DatabaseFixture) -> CronSchedule {
    future_once_in(fixture, 2).await
}

pub(super) async fn future_once_in(fixture: &DatabaseFixture, seconds: i64) -> CronSchedule {
    let now = fixture.store.clock_unix_ms().await.unwrap();
    let at = utc((now / 1_000 + seconds) * 1_000);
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

/// 毫秒时刻换成 UTC 日历字段，供测试拼装 cron 表达式。
fn utc(millis: i64) -> ZonedDateTime {
    Timestamp::from_millisecond(millis)
        .unwrap()
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
}

/// 控制超时同样约束计划写入，慢库上会出现 `CronCommitUnknown`；同一表达式与载荷重发收敛到同一计划。
pub(super) async fn schedule_idempotently<T: TaskSpec + Clone>(
    service: &TaskService,
    schedule: CronSchedule,
    task: T,
) -> CronHandle<T> {
    let schedule = async {
        loop {
            match service.schedule_cron(schedule.clone(), task.clone()).await {
                Ok(handle) => return handle,
                Err(CronScheduleError::Storage(
                    TaskStoreError::CronCommitUnknown(_) | TaskStoreError::Overloaded,
                )) => {}
                Err(error) => panic!("{error:?}"),
            }
        }
    };
    tokio::time::timeout(STORAGE_SETTLE, schedule)
        .await
        .unwrap()
}

/// 取消幂等：结果未知时重发，直到存储确认；只用于不断言取消结局的收尾。
pub(super) async fn cancel_idempotently<T: TaskSpec>(handle: &CronHandle<T>) {
    let cancel = async {
        loop {
            match handle.cancel().await {
                Ok(_) => return,
                Err(
                    CronControlError::Unavailable
                    | CronControlError::Storage(
                        TaskStoreError::CronCommitUnknown(_)
                        | TaskStoreError::Overloaded
                        | TaskStoreError::Unavailable,
                    ),
                ) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(error) => panic!("{error:?}"),
            }
        }
    };
    tokio::time::timeout(STORAGE_SETTLE, cancel).await.unwrap()
}

pub(super) async fn wait_occurrences<T: TaskSpec>(
    handle: &CronHandle<T>,
    count: usize,
) -> Vec<CronOccurrence<T>> {
    tokio::time::timeout(EVENT_LIMIT, async {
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
    let handle = schedule_idempotently(
        &original.service,
        every_second().with_misfire(kxed_runtime::task::CronMisfire::CatchUp),
        Probe {
            wait: false,
            failures: 0,
        },
    )
    .await;
    let first = fixture
        .store
        .get_cron(handle.id())
        .await
        .unwrap()
        .unwrap()
        .next_due_unix_ms
        .unwrap();
    original.service.shutdown().await.unwrap();
    until_async(async || fixture.store.clock_unix_ms().await.unwrap() >= first + 2_100).await;
    assert!(original.state.attempts.lock().unwrap().is_empty());
    let mut recovery = settings();
    recovery.cron_catch_up_limit = 1;
    recovery.cron_scan_limit = 1;
    let restarted = Host::with_settings(Arc::new(fixture.reconnect().await), 2, recovery).await;
    let recovered = restarted
        .service
        .lookup_cron::<Probe>(handle.id())
        .await
        .unwrap();
    let records = wait_occurrences(&recovered, 3).await;
    cancel_idempotently(&recovered).await;
    assert_eq!(
        records
            .iter()
            .take(3)
            .map(|item| item.occurrence_id().scheduled_unix_ms())
            .collect::<Vec<_>>(),
        vec![first, first + 1_000, first + 2_000]
    );
    for occurrence in records.iter().take(3) {
        let outcome = tokio::time::timeout(EVENT_LIMIT, settled(occurrence.handle()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 0)));
        assert!(
            restarted
                .state
                .origins
                .lock()
                .unwrap()
                .contains(&TaskOrigin::Cron(occurrence.occurrence_id()))
        );
    }
    restarted.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn cross_instance_cancel_preserves_accepted_work_and_prior_handles_cannot_cancel_a_rebuild() {
    let fixture = DatabaseFixture::new().await;
    let mut config = settings();
    config.storage_lease_duration = UNTESTED_LEASE;
    config.control_timeout = Some(UNTESTED_DEADLINE);
    let left = Host::with_settings(Arc::new(fixture.store.clone()), 1, config.clone()).await;
    let right = Host::with_settings(Arc::new(fixture.reconnect().await), 2, config).await;
    let initial = left
        .service
        .schedule_cron(
            every_second(),
            Probe {
                wait: true,
                failures: 0,
            },
        )
        .await
        .unwrap();
    let other = right
        .service
        .lookup_cron::<Probe>(initial.id())
        .await
        .unwrap();
    let duplicate = right
        .service
        .schedule_cron(
            every_second(),
            Probe {
                wait: true,
                failures: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(initial.id(), duplicate.id());
    let accepted = wait_occurrences(&initial, 1).await;
    until(|| {
        !left.state.attempts.lock().unwrap().is_empty()
            || !right.state.attempts.lock().unwrap().is_empty()
    })
    .await;
    // 已接纳的 occurrence 卡在门控上；取消计划不波及已接纳任务，放行后仍以 Succeeded 结算。
    assert_eq!(other.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    let rebuilt = left
        .service
        .schedule_cron(
            every_second(),
            Probe {
                wait: true,
                failures: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(initial.id(), rebuilt.id());
    assert_eq!(
        initial.cancel().await.unwrap(),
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
            tokio::time::timeout(EVENT_LIMIT, settled(occurrence.handle()))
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
