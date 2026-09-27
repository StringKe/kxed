use crate::support;

use kxed_task::{
    InstanceTrigger, ResultReadError, TaskControlError, TaskFailure, TaskOutcome, TaskService,
    TaskSettings, TaskStatus, TaskSubmitError,
};
use std::time::Duration;
use support::{gate, options, settle, wait_for, EchoTask, GateTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 4;
    settings.ready_bytes = 1_024;
    settings.scheduled_items = 4;
    settings.scheduled_bytes = 1_024;
    settings.scheduled_horizon = Duration::from_secs(300);
    settings.running_concurrency = 1;
    settings.result_items = 4;
    settings.result_bytes = 1_024;
    settings.result_ttl = Duration::from_secs(30);
    settings.idempotency_items = 8;
    settings.idempotency_key_bytes = 1_024;
    settings.cron_schedules = 4;
    settings.cron_occurrences = 4;
    settings.graph_child_items = 8;
    settings.graph_child_payload_bytes = 8_192;
    settings.graph_child_result_items = 8;
    settings.graph_child_result_bytes = 8_192;
    settings.graph_per_root_children = 4;
    settings.graph_per_root_in_flight = 1;
    settings.graph_per_root_bytes = 8_192;
    settings.graph_total_bytes = 16_384;
    settings.graph_reorder_window = 2;
    settings.admission_deadline = Duration::from_secs(2);
    settings.control_deadline = Duration::from_secs(2);
    settings
}

fn blocked(id: u64, padding: usize) -> GateTask {
    GateTask {
        id,
        padding: vec![0; padding],
        cooperative: false,
    }
}

#[tokio::test(start_paused = true)]
async fn ready_item_and_byte_capacity_are_independent_and_held_while_running() {
    let mut item_limits = settings();
    item_limits.ready_items = 1;
    let item_service = TaskService::new(item_limits).unwrap();
    item_service.register_normal::<GateTask>().unwrap();
    let first = item_service
        .submit(blocked(10, 0), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&first, TaskStatus::Running).await;
    let waiting = tokio::spawn({
        let service = item_service.clone();
        async move {
            service
                .submit(blocked(11, 0), InstanceTrigger::Now, options(128))
                .await
        }
    });
    settle().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(matches!(
        waiting.await.unwrap(),
        Err(TaskSubmitError::AdmissionTimeout)
    ));
    first.cancel().await.unwrap();
    item_service.shutdown().await.unwrap();

    let payload_bytes = postcard::to_allocvec(&blocked(20, 28)).unwrap().len();
    let mut byte_limits = settings();
    byte_limits.ready_items = 2;
    byte_limits.ready_bytes = payload_bytes;
    let byte_service = TaskService::new(byte_limits).unwrap();
    byte_service.register_normal::<GateTask>().unwrap();
    let first = byte_service
        .submit(blocked(20, 28), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&first, TaskStatus::Running).await;
    let waiting = tokio::spawn({
        let service = byte_service.clone();
        async move {
            service
                .submit(blocked(21, 28), InstanceTrigger::Now, options(128))
                .await
        }
    });
    settle().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(matches!(
        waiting.await.unwrap(),
        Err(TaskSubmitError::AdmissionTimeout)
    ));
    first.cancel().await.unwrap();
    byte_service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn scheduled_item_and_byte_capacity_are_independent() {
    let mut item_limits = settings();
    item_limits.scheduled_items = 1;
    let item_service = TaskService::new(item_limits).unwrap();
    item_service.register_normal::<GateTask>().unwrap();
    let first = item_service
        .submit(
            blocked(30, 0),
            InstanceTrigger::after(Duration::from_secs(100)).unwrap(),
            options(128),
        )
        .await
        .unwrap();
    let waiting = tokio::spawn({
        let service = item_service.clone();
        async move {
            service
                .submit(
                    blocked(31, 0),
                    InstanceTrigger::after(Duration::from_secs(100)).unwrap(),
                    options(128),
                )
                .await
        }
    });
    settle().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(matches!(
        waiting.await.unwrap(),
        Err(TaskSubmitError::AdmissionTimeout)
    ));
    first.cancel().await.unwrap();
    item_service.shutdown().await.unwrap();

    let payload_bytes = postcard::to_allocvec(&blocked(32, 28)).unwrap().len();
    let mut byte_limits = settings();
    byte_limits.scheduled_items = 2;
    byte_limits.scheduled_bytes = payload_bytes;
    let byte_service = TaskService::new(byte_limits).unwrap();
    byte_service.register_normal::<GateTask>().unwrap();
    let first = byte_service
        .submit(
            blocked(32, 28),
            InstanceTrigger::after(Duration::from_secs(100)).unwrap(),
            options(128),
        )
        .await
        .unwrap();
    let waiting = tokio::spawn({
        let service = byte_service.clone();
        async move {
            service
                .submit(
                    blocked(33, 28),
                    InstanceTrigger::after(Duration::from_secs(100)).unwrap(),
                    options(128),
                )
                .await
        }
    });
    settle().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(matches!(
        waiting.await.unwrap(),
        Err(TaskSubmitError::AdmissionTimeout)
    ));
    first.cancel().await.unwrap();
    byte_service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn result_items_are_never_evicted_before_ttl() {
    let mut limits = settings();
    limits.result_items = 1;
    limits.result_ttl = Duration::from_secs(5);
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    let first_outcome = first.result().await.unwrap();
    let waiting = tokio::spawn({
        let service = service.clone();
        async move {
            service
                .submit(EchoTask(vec![2]), InstanceTrigger::Now, options(128))
                .await
        }
    });
    settle().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(matches!(
        waiting.await.unwrap(),
        Err(TaskSubmitError::AdmissionTimeout)
    ));
    assert_eq!(
        first.result().await.unwrap().as_ref(),
        first_outcome.as_ref()
    );
    tokio::time::advance(Duration::from_secs(3)).await;
    settle().await;
    assert_eq!(first.result().await, Err(ResultReadError::ResultExpired));
    let second = service
        .submit(EchoTask(vec![2]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    assert_eq!(
        second.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![2])
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn result_bytes_shrink_to_complete_wire_but_running_reservation_stays_maximal() {
    let mut limits = settings();
    limits.result_items = 2;
    limits.result_bytes = 140;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    first.result().await.unwrap();
    let second = service
        .submit(EchoTask(vec![2]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    second.result().await.unwrap();
    service.shutdown().await.unwrap();

    let mut limits = settings();
    limits.result_items = 2;
    limits.result_bytes = 128;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GateTask>().unwrap();
    let running = service
        .submit(blocked(40, 0), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&running, TaskStatus::Running).await;
    let waiting = tokio::spawn({
        let service = service.clone();
        async move {
            service
                .submit(blocked(41, 0), InstanceTrigger::Now, options(128))
                .await
        }
    });
    settle().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(matches!(
        waiting.await.unwrap(),
        Err(TaskSubmitError::AdmissionTimeout)
    ));
    running.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn oversized_result_is_a_failed_typed_outcome() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit(EchoTask(vec![7; 100]), InstanceTrigger::Now, options(64))
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::ResultTooLarge { limit: 64 })
    );
    assert_eq!(handle.status().await.unwrap(), TaskStatus::Failed);
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn drain_cancels_future_schedules_and_finishes_accepted_ready_work() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    service.register_normal::<GateTask>().unwrap();
    let scheduled = service
        .submit(
            EchoTask(vec![1]),
            InstanceTrigger::after(Duration::from_secs(100)).unwrap(),
            options(128),
        )
        .await
        .unwrap();
    let running = service
        .submit(blocked(50, 0), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&running, TaskStatus::Running).await;
    let draining = tokio::spawn({
        let service = service.clone();
        async move { service.drain().await }
    });
    settle().await;
    assert!(matches!(
        service
            .submit(EchoTask(vec![]), InstanceTrigger::Now, options(128))
            .await,
        Err(TaskSubmitError::Closed)
    ));
    assert_eq!(
        scheduled.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    gate(50).notify_waiters();
    assert_eq!(draining.await.unwrap(), Ok(()));
    assert_eq!(
        running.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(0)
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn drain_timeout_and_shutdown_are_bounded() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<GateTask>().unwrap();
    let running = service
        .submit(blocked(60, 0), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&running, TaskStatus::Running).await;
    let draining = tokio::spawn({
        let service = service.clone();
        async move { service.drain_for(Duration::from_secs(2)).await }
    });
    settle().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(draining.await.unwrap(), Err(TaskControlError::Timeout));
    service.shutdown().await.unwrap();
    assert_eq!(running.result().await, Err(ResultReadError::ResultExpired));
}
