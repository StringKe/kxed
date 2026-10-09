use crate::support;

use futures_util::future::join_all;
use kxed_task::{
    CancellationToken, RetryPolicy, Submit, TaskOutcome, TaskService, TaskSettings, TaskStatus,
    TaskSubmitError,
};
use std::future::IntoFuture;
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

fn keyed(service: &TaskService, task: CountingTask, key: &str) -> Submit<'static, CountingTask> {
    service.submit(task).key(key).max_result(128)
}

#[tokio::test(start_paused = true)]
async fn sixty_four_concurrent_submissions_share_one_task_and_handler() {
    let _serial = SERIAL_TEST.lock().await;
    SERIALIZATIONS.store(0, Ordering::Release);
    COUNTING_RUNS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<CountingTask>().unwrap();
    let submissions = (0..64).map(|_| {
        service
            .submit(CountingTask(7))
            .key("concurrent")
            .max_result(128)
            .into_future()
    });
    let handles = join_all(submissions)
        .await
        .into_iter()
        .map(Result::unwrap)
        .collect::<Vec<_>>();
    let id = handles[0].id();
    assert!(handles.iter().all(|handle| handle.id() == id));
    assert_eq!(
        handles[0].outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    assert_eq!(SERIALIZATIONS.load(Ordering::Acquire), 64);
    assert_eq!(COUNTING_RUNS.load(Ordering::Acquire), 1);
    service.shutdown().await.unwrap();
}

async fn assert_conflict(first: Submit<'_, CountingTask>, second: Submit<'_, CountingTask>) {
    first.await.unwrap();
    assert!(matches!(
        second.await,
        Err(TaskSubmitError::IdempotencyConflict)
    ));
}

#[tokio::test(start_paused = true)]
async fn every_public_fingerprint_field_conflicts_fail_closed() {
    let _serial = SERIAL_TEST.lock().await;
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<CountingTask>().unwrap();
    let submit = |task, key| keyed(&service, task, key);
    assert_conflict(
        submit(CountingTask(1), "payload"),
        submit(CountingTask(2), "payload"),
    )
    .await;
    assert_conflict(
        submit(CountingTask(3), "trigger"),
        submit(CountingTask(3), "trigger").after(Duration::from_secs(2)),
    )
    .await;
    assert_conflict(
        submit(CountingTask(4), "result"),
        submit(CountingTask(4), "result").max_result(192),
    )
    .await;
    assert_conflict(
        submit(CountingTask(5), "linked"),
        submit(CountingTask(5), "linked").cancellation(CancellationToken::new()),
    )
    .await;
    assert_conflict(
        submit(CountingTask(6), "retry"),
        submit(CountingTask(6), "retry").retry(RetryPolicy::fixed(2, Duration::ZERO)),
    )
    .await;
    let deadline = SystemTime::now() + Duration::from_secs(30);
    assert_conflict(
        submit(CountingTask(7), "deadline").deadline(deadline),
        submit(CountingTask(7), "deadline").deadline(deadline + Duration::from_secs(1)),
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
        .submit(CountingTask(9))
        .key("pre-cancel")
        .max_result(128)
        .await
        .unwrap();
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        keyed(&service, CountingTask(9), "pre-cancel")
            .cancellation(cancelled)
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
        .submit(task.clone())
        .key("canonical")
        .max_result(128)
        .cancellation(first_token.clone())
        .await
        .unwrap();
    wait_for(&first, TaskStatus::Running).await;
    let duplicate = service
        .submit(task)
        .key("canonical")
        .max_result(128)
        .cancellation(other_token.clone())
        .await
        .unwrap();
    assert_eq!(duplicate.id(), first.id());
    other_token.cancel();
    settle().await;
    assert_eq!(first.status().await.unwrap(), TaskStatus::Running);
    first_token.cancel();
    assert_eq!(
        first.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn retry_keeps_the_same_idempotent_root() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<FlakyTask>().unwrap();
    let retry = RetryPolicy::fixed(2, Duration::ZERO).idempotent();
    let submit = || {
        service
            .submit(FlakyTask { fail_before: 1 })
            .key("retry-root")
            .max_result(128)
            .retry(retry)
    };
    let first = submit().await.unwrap();
    let duplicate = submit().await.unwrap();
    assert_eq!(duplicate.id(), first.id());
    assert_eq!(
        first.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1)
    );
    service.shutdown().await.unwrap();
}
