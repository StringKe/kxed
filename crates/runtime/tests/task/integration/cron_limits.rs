use crate::support;

use kxed_runtime::task::{
    CronOccurrence, CronOccurrenceCursor, CronReadError, CronSchedule, CronScheduleError,
    TaskService, TaskServiceError, TaskSettings, TaskSpec,
};
use std::time::Duration;
use support::{settle, EchoTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 8;
    settings.ready_bytes = 8_192;
    settings.scheduled_items = 8;
    settings.scheduled_bytes = 8_192;
    settings.scheduled_horizon = Duration::from_secs(300);
    settings.concurrency = 2;
    settings.result_items = 8;
    settings.result_bytes = 8_192;
    settings.result_ttl = Duration::from_secs(5);
    settings.idempotency_items = 16;
    settings.idempotency_key_bytes = 4_096;
    settings.cron_schedules = 8;
    settings.cron_occurrences = 8;
    settings.map_child_items = 16;
    settings.map_child_payload_bytes = 16_384;
    settings.map_child_result_items = 16;
    settings.map_child_result_bytes = 16_384;
    settings.map_per_root_children = 8;
    settings.map_per_root_in_flight = 2;
    settings.map_per_root_bytes = 8_192;
    settings.map_total_bytes = 16_384;
    settings.map_reorder_window = 2;
    settings.admission_timeout = Duration::from_secs(2);
    settings.control_timeout = Some(Duration::from_secs(2));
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
    handle: &kxed_runtime::task::CronHandle<T>,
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
    handle: &kxed_runtime::task::CronHandle<T>,
    previous: kxed_runtime::task::CronOccurrenceId,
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
    let rejected = |result: Result<kxed_runtime::task::CronHandle<EchoTask>, CronScheduleError>| {
        matches!(
            result,
            Err(CronScheduleError::InvalidSchedule(
                kxed_runtime::task::TriggerError::CronPolicyNeedsStorage
            ))
        )
    };
    let catch_up = schedule().with_misfire(kxed_runtime::task::CronMisfire::CatchUp);
    let queued = schedule().with_overlap(kxed_runtime::task::CronOverlap::Queue);
    assert!(rejected(
        service.schedule_cron(catch_up, EchoTask(vec![1])).await
    ));
    assert!(rejected(
        service
            .declare_cron("nightly", queued, EchoTask(vec![1]))
            .await
    ));
    let accepted = service
        .schedule_cron(schedule(), EchoTask(vec![1]))
        .await
        .unwrap();
    accepted.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn retained_occurrence_owns_capacity_until_ttl() {
    let mut limits = settings();
    limits.cron_occurrences = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let cron = service
        .schedule_cron(schedule(), EchoTask(vec![1]))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let first = wait_occurrences(&cron, 1).await.remove(0);
    first.handle().outcome().await.unwrap();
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
    replacement.handle().outcome().await.unwrap();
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
        .schedule_cron(schedule(), EchoTask(vec![1]))
        .await
        .unwrap();
    let contender_service = service.clone();
    let contender = tokio::spawn(async move {
        contender_service
            .schedule_cron(schedule(), EchoTask(vec![2]))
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
