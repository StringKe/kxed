use crate::support;

use kxed_task::{
    CronOccurrence, CronOccurrenceCursor, CronReadError, CronSchedule, CronScheduleError,
    RetryPolicy, TaskOutcome, TaskService, TaskServiceError, TaskSettings, TaskSpec,
};
use std::time::Duration;
use support::{options, settle, EchoTask, FlakyTask, TimeoutTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 8;
    settings.ready_bytes = 8_192;
    settings.scheduled_items = 8;
    settings.scheduled_bytes = 8_192;
    settings.scheduled_horizon = Duration::from_secs(300);
    settings.running_concurrency = 2;
    settings.result_items = 8;
    settings.result_bytes = 8_192;
    settings.result_ttl = Duration::from_secs(5);
    settings.idempotency_items = 16;
    settings.idempotency_key_bytes = 4_096;
    settings.cron_schedules = 8;
    settings.cron_occurrences = 8;
    settings.graph_child_items = 16;
    settings.graph_child_payload_bytes = 16_384;
    settings.graph_child_result_items = 16;
    settings.graph_child_result_bytes = 16_384;
    settings.graph_per_root_children = 8;
    settings.graph_per_root_in_flight = 2;
    settings.graph_per_root_bytes = 8_192;
    settings.graph_total_bytes = 16_384;
    settings.graph_reorder_window = 2;
    settings.admission_deadline = Duration::from_secs(2);
    settings.control_deadline = Some(Duration::from_secs(2));
    settings
}

type CronField = fn(&mut TaskSettings) -> &mut usize;

#[tokio::test]
async fn cron_settings_accept_their_bounds_and_fail_closed_outside_them() {
    let fields: [(&str, usize, CronField); 5] = [
        ("cron_schedules", 1_024, |s| &mut s.cron_schedules),
        ("cron_occurrences", 1_024, |s| &mut s.cron_occurrences),
        ("cron_scan_limit", 32, |s| &mut s.cron_scan_limit),
        ("cron_catch_up_limit", 32, |s| &mut s.cron_catch_up_limit),
        ("cron_transfer_limit", 32, |s| &mut s.cron_transfer_limit),
    ];
    for (name, max, field) in fields {
        let mut at_limit = TaskSettings::default();
        *field(&mut at_limit) = max;
        assert!(at_limit.validate().is_ok(), "{name} = {max}");
        for invalid in [0, max + 1] {
            let mut rejected = TaskSettings::default();
            *field(&mut rejected) = invalid;
            assert_eq!(rejected.validate().unwrap_err().field, name);
            match TaskService::new(rejected) {
                Err(TaskServiceError::Settings(error)) => assert_eq!(error.field, name),
                Err(other) => panic!("{name} = {invalid} failed with {other}"),
                Ok(_) => panic!("{name} = {invalid} started a TaskService"),
            }
        }
    }
}

fn schedule() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

async fn wait_occurrences<T: TaskSpec>(
    handle: &kxed_task::CronHandle<T>,
    count: usize,
) -> Vec<CronOccurrence<T>> {
    for _ in 0..128 {
        let occurrences = handle
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap();
        if occurrences.len() >= count {
            return occurrences;
        }
        tokio::task::yield_now().await;
    }
    panic!("Cron occurrence count did not reach {count}");
}

async fn wait_replacement<T: TaskSpec>(
    handle: &kxed_task::CronHandle<T>,
    previous: kxed_task::CronOccurrenceId,
) -> CronOccurrence<T> {
    for _ in 0..128 {
        if let Some(occurrence) = handle
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .into_iter()
            .find(|occurrence| occurrence.occurrence_id() != previous)
        {
            return occurrence;
        }
        tokio::task::yield_now().await;
    }
    panic!("Cron retained capacity was not released after TTL");
}

/// 内存计划的宣告只带表达式，对端无从执行 misfire 与 overlap；两个入口都在登记前拒绝，不静默按缺省触发。
#[tokio::test]
async fn explicit_memory_mode_rejects_misfire_and_overlap_policies() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let rejected = |result: Result<kxed_task::CronHandle<EchoTask>, CronScheduleError>| {
        matches!(
            result,
            Err(CronScheduleError::InvalidSchedule(
                kxed_task::TriggerError::CronPolicyNeedsStorage
            ))
        )
    };
    let latest = schedule().with_misfire(kxed_task::CronMisfire::Latest);
    let queued = schedule().with_overlap(kxed_task::CronOverlap::Queue);
    assert!(rejected(
        service
            .schedule_cron(EchoTask(vec![1]), latest, options(128))
            .await
    ));
    assert!(rejected(
        service
            .declare_cron("nightly", EchoTask(vec![1]), queued, options(128))
            .await
    ));
    let accepted = service
        .schedule_cron(EchoTask(vec![1]), schedule(), options(128))
        .await
        .unwrap();
    accepted.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn relative_timeout_and_retry_apply_per_occurrence() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<TimeoutTask>().unwrap();
    service.register_normal::<FlakyTask>().unwrap();
    let timed = service
        .schedule_cron(
            TimeoutTask,
            schedule(),
            options(128).with_timeout(Duration::from_secs(2)),
        )
        .await
        .unwrap();
    let retried = service
        .schedule_cron(
            FlakyTask { fail_before: 1 },
            schedule(),
            options(128).with_retry(
                RetryPolicy::fixed(2, Duration::ZERO)
                    .with_retryable_failures(&[kxed_task::RetryableFailure::Business]),
            ),
        )
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let timed_occurrence = wait_occurrences(&timed, 1).await.remove(0);
    let retried_occurrence = wait_occurrences(&retried, 1).await.remove(0);
    assert_eq!(
        retried_occurrence.handle().result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1)
    );
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        timed_occurrence.handle().result().await.unwrap().as_ref(),
        &TaskOutcome::DeadlineExceeded
    );
    timed.cancel().await.unwrap();
    retried.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn retained_occurrence_owns_capacity_until_ttl() {
    let mut limits = settings();
    limits.cron_occurrences = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let cron = service
        .schedule_cron(EchoTask(vec![1]), schedule(), options(128))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let first = wait_occurrences(&cron, 1).await.remove(0);
    first.handle().result().await.unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    let retained = cron
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].occurrence_id(), first.occurrence_id());

    tokio::time::advance(Duration::from_secs(5)).await;
    let replacement = wait_replacement(&cron, first.occurrence_id()).await;
    assert_ne!(replacement.occurrence_id(), first.occurrence_id());
    replacement.handle().result().await.unwrap();
    cron.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn active_schedule_capacity_times_out_and_cancel_prevents_future_occurrences() {
    let mut limits = settings();
    limits.cron_schedules = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = service
        .schedule_cron(EchoTask(vec![1]), schedule(), options(128))
        .await
        .unwrap();
    let contender_service = service.clone();
    let contender = tokio::spawn(async move {
        contender_service
            .schedule_cron(EchoTask(vec![2]), schedule(), options(128))
            .await
    });
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(matches!(
        contender.await.unwrap(),
        Err(CronScheduleError::AdmissionTimeout)
    ));
    first.cancel().await.unwrap();
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert!(
        first
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len()
            <= 2
    );
    assert!(matches!(
        first.occurrences(CronOccurrenceCursor::Start, 0).await,
        Err(CronReadError::InvalidLimit)
    ));
    service.shutdown().await.unwrap();
}
