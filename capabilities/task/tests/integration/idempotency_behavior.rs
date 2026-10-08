use crate::support;

use futures_util::future::join_all;
use kxed_task::{
    CancellationToken, IdempotencyKey, InstanceTrigger, RetryPolicy, TaskOptions, TaskOutcome,
    TaskService, TaskSettings, TaskStatus, TaskSubmitError,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};
use support::{
    settle, wait_for, CountingTask, FlakyTask, GateTask, COUNTING_RUNS, SERIALIZATIONS, SERIAL_TEST,
};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 16;
    settings.ready_bytes = 16_384;
    settings.scheduled_items = 16;
    settings.scheduled_bytes = 16_384;
    settings.scheduled_horizon = Duration::from_secs(120);
    settings.running_concurrency = 4;
    settings.graph_per_root_in_flight = 4;
    settings.result_items = 16;
    settings.result_bytes = 16_384;
    settings.result_ttl = Duration::from_secs(5);
    settings.idempotency_items = 32;
    settings.idempotency_key_bytes = 4_096;
    settings.admission_deadline = Duration::from_secs(1);
    settings.control_deadline = Some(Duration::from_secs(1));
    settings
}

fn key(value: &str) -> IdempotencyKey {
    IdempotencyKey::new(value).unwrap()
}

fn keyed(value: &str, limit: usize) -> TaskOptions {
    TaskOptions::default()
        .with_max_result(limit)
        .with_idempotency_key(key(value))
}

#[tokio::test(start_paused = true)]
async fn sixty_four_concurrent_submissions_share_one_task_and_handler() {
    let _serial = SERIAL_TEST.lock().await;
    SERIALIZATIONS.store(0, Ordering::Release);
    COUNTING_RUNS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<CountingTask>().unwrap();
    let submissions = (0..64).map(|_| {
        service.submit(
            CountingTask(7),
            InstanceTrigger::Now,
            keyed("concurrent", 128),
        )
    });
    let handles = join_all(submissions)
        .await
        .into_iter()
        .map(Result::unwrap)
        .collect::<Vec<_>>();
    let id = handles[0].id();
    assert!(handles.iter().all(|handle| handle.id() == id));
    assert_eq!(
        handles[0].result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    assert_eq!(SERIALIZATIONS.load(Ordering::Acquire), 64);
    assert_eq!(COUNTING_RUNS.load(Ordering::Acquire), 1);
    service.shutdown().await.unwrap();
}

async fn assert_conflict(
    service: &TaskService,
    first: CountingTask,
    first_trigger: InstanceTrigger,
    first_options: TaskOptions,
    second: CountingTask,
    second_trigger: InstanceTrigger,
    second_options: TaskOptions,
) {
    service
        .submit(first, first_trigger, first_options)
        .await
        .unwrap();
    assert!(matches!(
        service.submit(second, second_trigger, second_options).await,
        Err(TaskSubmitError::IdempotencyConflict)
    ));
}

#[tokio::test(start_paused = true)]
async fn every_public_fingerprint_field_conflicts_fail_closed() {
    let _serial = SERIAL_TEST.lock().await;
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<CountingTask>().unwrap();
    assert_conflict(
        &service,
        CountingTask(1),
        InstanceTrigger::Now,
        keyed("payload", 128),
        CountingTask(2),
        InstanceTrigger::Now,
        keyed("payload", 128),
    )
    .await;
    assert_conflict(
        &service,
        CountingTask(3),
        InstanceTrigger::Now,
        keyed("trigger", 128),
        CountingTask(3),
        InstanceTrigger::after(Duration::from_secs(2)).unwrap(),
        keyed("trigger", 128),
    )
    .await;
    assert_conflict(
        &service,
        CountingTask(4),
        InstanceTrigger::Now,
        keyed("result", 128),
        CountingTask(4),
        InstanceTrigger::Now,
        keyed("result", 192),
    )
    .await;
    let linked = CancellationToken::new();
    assert_conflict(
        &service,
        CountingTask(5),
        InstanceTrigger::Now,
        keyed("linked", 128),
        CountingTask(5),
        InstanceTrigger::Now,
        keyed("linked", 128).with_cancellation(linked),
    )
    .await;
    let retry = RetryPolicy::fixed(2, Duration::ZERO).unwrap();
    assert_conflict(
        &service,
        CountingTask(6),
        InstanceTrigger::Now,
        keyed("retry", 128),
        CountingTask(6),
        InstanceTrigger::Now,
        keyed("retry", 128).with_retry(retry),
    )
    .await;
    let deadline = SystemTime::now() + Duration::from_secs(30);
    assert_conflict(
        &service,
        CountingTask(7),
        InstanceTrigger::Now,
        keyed("deadline", 128).with_deadline(deadline),
        CountingTask(7),
        InstanceTrigger::Now,
        keyed("deadline", 128).with_deadline(deadline + Duration::from_secs(1)),
    )
    .await;
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn precancel_wins_before_encode_and_first_linked_token_is_canonical() {
    let _serial = SERIAL_TEST.lock().await;
    SERIALIZATIONS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<CountingTask>().unwrap();
    service
        .submit(
            CountingTask(9),
            InstanceTrigger::Now,
            keyed("pre-cancel", 128),
        )
        .await
        .unwrap();
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        service
            .submit(
                CountingTask(9),
                InstanceTrigger::Now,
                keyed("pre-cancel", 128).with_cancellation(cancelled),
            )
            .await,
        Err(TaskSubmitError::CancelledBeforeAdmission)
    ));
    assert_eq!(SERIALIZATIONS.load(Ordering::Acquire), 1);

    service.register_normal::<GateTask>().unwrap();
    let first_token = CancellationToken::new();
    let other_token = CancellationToken::new();
    let task = GateTask {
        id: 901,
        padding: Vec::new(),
        cooperative: false,
    };
    let first = service
        .submit(
            task.clone(),
            InstanceTrigger::Now,
            keyed("canonical", 128).with_cancellation(first_token.clone()),
        )
        .await
        .unwrap();
    wait_for(&first, TaskStatus::Running).await;
    let duplicate = service
        .submit(
            task,
            InstanceTrigger::Now,
            keyed("canonical", 128).with_cancellation(other_token.clone()),
        )
        .await
        .unwrap();
    assert_eq!(duplicate.id(), first.id());
    other_token.cancel();
    settle().await;
    assert_eq!(first.status().await.unwrap(), TaskStatus::Running);
    first_token.cancel();
    assert_eq!(
        first.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn retry_keeps_the_same_idempotent_root() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<FlakyTask>().unwrap();
    let retry = RetryPolicy::fixed(2, Duration::ZERO)
        .unwrap()
        .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
        .unwrap();
    let options = keyed("retry-root", 128).with_retry(retry);
    let first = service
        .submit(
            FlakyTask { fail_before: 1 },
            InstanceTrigger::Now,
            options.clone(),
        )
        .await
        .unwrap();
    let duplicate = service
        .submit(FlakyTask { fail_before: 1 }, InstanceTrigger::Now, options)
        .await
        .unwrap();
    assert_eq!(duplicate.id(), first.id());
    assert_eq!(
        first.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1)
    );
    service.shutdown().await.unwrap();
}
