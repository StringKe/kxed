use crate::support;

use kxed_task::{
    CancellationToken, CronCancelOutcome, CronLookupError, CronOccurrence, CronOccurrenceCursor,
    CronSchedule, CronScheduleError, InstanceTrigger, TaskOptionsError, TaskOrigin, TaskOutcome,
    TaskService, TaskSettings, TaskSpec, TaskStatus,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};
use support::{
    options, settle, wait_for, CountingTask, EchoTask, GateTask, OriginTask, COUNTING_RUNS,
    SERIALIZATIONS, SERIAL_TEST,
};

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

fn every_second() -> CronSchedule {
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
    panic!("Cron schedule did not publish {count} occurrences");
}

#[test]
fn cron_contract_normalizes_utc_fields_and_round_trips_ids() {
    assert_eq!(
        CronSchedule::parse("*/5 * * * *").unwrap().normalized(),
        "0 */5 * * * * *"
    );
    assert_eq!(
        CronSchedule::parse("*/2 * * * * *").unwrap().normalized(),
        "*/2 * * * * * *"
    );
    assert_eq!(
        CronSchedule::parse("0 */2 * * * * 2099")
            .unwrap()
            .normalized(),
        "0 */2 * * * * 2099"
    );
    assert!(CronSchedule::parse("TZ=Asia/Dubai * * * * *").is_err());
    let schedule_id = "00112233445566778899aabbccddeeff"
        .parse::<kxed_task::CronScheduleId>()
        .unwrap();
    assert_eq!(schedule_id.to_string().parse(), Ok(schedule_id));
    let occurrence = format!("{schedule_id}:123456789:{}", u32::MAX)
        .parse::<kxed_task::CronOccurrenceId>()
        .unwrap();
    assert_eq!(occurrence.sequence(), u32::MAX);
    assert_eq!(occurrence.to_string().parse(), Ok(occurrence));
}

#[tokio::test(start_paused = true)]
async fn cron_options_reject_absolute_deadline_and_linked_token() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let absolute = options(128).with_deadline(SystemTime::now() + Duration::from_secs(60));
    assert!(matches!(
        service
            .schedule_cron(EchoTask(vec![1]), every_second(), absolute)
            .await,
        Err(CronScheduleError::InvalidOptions(
            TaskOptionsError::CronAbsoluteDeadline
        ))
    ));
    let linked = options(128).with_cancellation(CancellationToken::new());
    assert!(matches!(
        service
            .schedule_cron(EchoTask(vec![1]), every_second(), linked)
            .await,
        Err(CronScheduleError::InvalidOptions(
            TaskOptionsError::CronLinkedCancellation
        ))
    ));
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn template_is_encoded_once_and_occurrences_have_cron_origin() {
    let _serial = SERIAL_TEST.lock().await;
    SERIALIZATIONS.store(0, Ordering::Release);
    COUNTING_RUNS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<CountingTask>().unwrap();
    service.register_normal::<OriginTask>().unwrap();
    let counting = service
        .schedule_cron(CountingTask(7), every_second(), options(128))
        .await
        .unwrap();
    let origin = service
        .schedule_cron(OriginTask, every_second(), options(256))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    let first = wait_occurrences(&counting, 1).await.remove(0);
    assert_eq!(
        first.handle().result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    let origin_occurrence = wait_occurrences(&origin, 1).await.remove(0);
    assert_eq!(
        origin_occurrence.handle().result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(TaskOrigin::Cron(origin_occurrence.occurrence_id()))
    );
    tokio::time::advance(Duration::from_secs(1)).await;
    let occurrences = wait_occurrences(&counting, 2).await;
    assert_ne!(occurrences[0].task_id(), occurrences[1].task_id());
    assert_eq!(
        occurrences[1].handle().result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    assert_eq!(SERIALIZATIONS.load(Ordering::Acquire), 1);
    assert_eq!(COUNTING_RUNS.load(Ordering::Acquire), 2);
    counting.cancel().await.unwrap();
    origin.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn cancel_retains_history_until_result_ttl() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<OriginTask>().unwrap();
    let handle = service
        .schedule_cron(OriginTask, every_second(), options(256))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let occurrence = wait_occurrences(&handle, 1).await.remove(0);
    occurrence.handle().result().await.unwrap();
    assert!(matches!(
        service.lookup_schedule::<EchoTask>(handle.id()).await,
        Err(CronLookupError::TypeMismatch { .. })
    ));
    assert_eq!(handle.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    assert_eq!(
        handle.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled
    );
    assert!(service
        .lookup_schedule::<OriginTask>(handle.id())
        .await
        .is_ok());
    tokio::time::advance(Duration::from_secs(6)).await;
    settle().await;
    assert!(matches!(
        service.lookup_schedule::<OriginTask>(handle.id()).await,
        Err(CronLookupError::NotFound)
    ));
    assert!(handle
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn occurrence_stays_scheduled_while_ready_capacity_is_owned() {
    let mut limits = settings();
    limits.ready_items = 1;
    limits.running_concurrency = 1;
    limits.graph_per_root_in_flight = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let blocker = service
        .submit(
            GateTask {
                id: 9_800,
                padding: Vec::new(),
                cooperative: false,
            },
            InstanceTrigger::Now,
            options(128),
        )
        .await
        .unwrap();
    wait_for(&blocker, TaskStatus::Running).await;
    let cron = service
        .schedule_cron(EchoTask(vec![9]), every_second(), options(128))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let occurrence = wait_occurrences(&cron, 1).await.remove(0);
    assert_eq!(
        occurrence.handle().status().await.unwrap(),
        TaskStatus::Scheduled
    );
    blocker.cancel().await.unwrap();
    assert_eq!(
        occurrence.handle().result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![9])
    );
    cron.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}
