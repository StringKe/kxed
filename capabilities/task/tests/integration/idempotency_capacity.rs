use crate::support;

use kxed_task::{
    IdempotencyKey, InstanceTrigger, TaskOptions, TaskOutcome, TaskService, TaskSettings,
    TaskStatus, TaskSubmitError,
};
use std::sync::atomic::Ordering;
use std::time::Duration;
use support::{
    settle, wait_for, CountingTask, EchoTask, GateTask, COUNTING_RUNS, SERIALIZATIONS, SERIAL_TEST,
};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 2;
    settings.ready_bytes = 2_048;
    settings.running_concurrency = 1;
    settings.graph_per_root_in_flight = 1;
    settings.result_items = 2;
    settings.result_bytes = 2_048;
    settings.result_ttl = Duration::from_secs(2);
    settings.idempotency_items = 2;
    settings.idempotency_key_bytes = 64;
    settings.admission_deadline = Duration::from_secs(1);
    settings.control_deadline = Some(Duration::from_secs(1));
    settings
}

fn keyed(value: &str, limit: usize) -> TaskOptions {
    TaskOptions::default()
        .with_max_result(limit)
        .with_idempotency_key(IdempotencyKey::new(value).unwrap())
}

#[tokio::test(start_paused = true)]
async fn pending_records_ignore_ttl_and_terminal_expiry_releases_item_capacity() {
    let _serial = SERIAL_TEST.lock().await;
    let mut limits = settings();
    limits.idempotency_items = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<CountingTask>().unwrap();
    let task = GateTask {
        id: 902,
        padding: Vec::new(),
        cooperative: false,
    };
    let first = service
        .submit(task.clone(), InstanceTrigger::Now, keyed("a", 128))
        .await
        .unwrap();
    wait_for(&first, TaskStatus::Running).await;
    tokio::time::advance(Duration::from_secs(3)).await;
    let duplicate = service
        .submit(task, InstanceTrigger::Now, keyed("a", 128))
        .await
        .unwrap();
    assert_eq!(duplicate.id(), first.id());
    let waiting = tokio::spawn({
        let service = service.clone();
        async move {
            service
                .submit(CountingTask(1), InstanceTrigger::Now, keyed("b", 128))
                .await
        }
    });
    settle().await;
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(matches!(
        waiting.await.unwrap(),
        Err(TaskSubmitError::AdmissionTimeout)
    ));
    first.cancel().await.unwrap();
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    let fresh = service
        .submit(CountingTask(1), InstanceTrigger::Now, keyed("b", 128))
        .await
        .unwrap();
    assert_eq!(
        fresh.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1)
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn key_byte_limit_rejects_after_one_encode_without_running() {
    let _serial = SERIAL_TEST.lock().await;
    SERIALIZATIONS.store(0, Ordering::Release);
    COUNTING_RUNS.store(0, Ordering::Release);
    let mut limits = settings();
    limits.idempotency_key_bytes = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<CountingTask>().unwrap();
    assert!(matches!(
        service
            .submit(CountingTask(2), InstanceTrigger::Now, keyed("ab", 128),)
            .await,
        Err(TaskSubmitError::TooLarge)
    ));
    assert_eq!(SERIALIZATIONS.load(Ordering::Acquire), 1);
    assert_eq!(COUNTING_RUNS.load(Ordering::Acquire), 0);
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn failed_fresh_admission_rolls_back_and_releases_ordered_capacity() {
    let mut limits = settings();
    limits.ready_items = 1;
    limits.result_items = 1;
    limits.result_ttl = Duration::from_secs(3);
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let held = service
        .submit(
            EchoTask(vec![1]),
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(128),
        )
        .await
        .unwrap();
    assert_eq!(
        held.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );
    let blocked = tokio::spawn({
        let service = service.clone();
        async move {
            service
                .submit(
                    EchoTask(vec![2]),
                    InstanceTrigger::Now,
                    keyed("rollback", 128),
                )
                .await
        }
    });
    settle().await;
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(matches!(
        blocked.await.unwrap(),
        Err(TaskSubmitError::ResultsFull)
    ));
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    let retry = service
        .submit(
            EchoTask(vec![2]),
            InstanceTrigger::Now,
            keyed("rollback", 128),
        )
        .await
        .unwrap();
    assert_eq!(
        retry.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![2])
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn terminal_record_reuses_until_ttl_then_allows_a_fresh_id() {
    let _serial = SERIAL_TEST.lock().await;
    COUNTING_RUNS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<CountingTask>().unwrap();
    let first = service
        .submit(CountingTask(3), InstanceTrigger::Now, keyed("ttl", 128))
        .await
        .unwrap();
    first.result().await.unwrap();
    let duplicate = service
        .submit(CountingTask(3), InstanceTrigger::Now, keyed("ttl", 128))
        .await
        .unwrap();
    assert_eq!(duplicate.id(), first.id());
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    let fresh = service
        .submit(CountingTask(3), InstanceTrigger::Now, keyed("ttl", 128))
        .await
        .unwrap();
    assert_ne!(fresh.id(), first.id());
    fresh.result().await.unwrap();
    assert_eq!(COUNTING_RUNS.load(Ordering::Acquire), 2);
    service.shutdown().await.unwrap();
}
