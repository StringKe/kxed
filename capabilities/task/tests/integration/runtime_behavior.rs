use crate::support;

use kxed_task::{
    CancelOutcome, CancellationToken, ResultReadError, RetryPolicy, TaskFailure, TaskLookupError,
    TaskOutcome, TaskService, TaskSettings, TaskStatus, TaskSubmitError,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use support::{
    settle, wait_for, BadOutputTask, EchoTask, FlakyTask, GateTask, PanicTask, TimeoutTask,
    TIMEOUT_STARTS,
};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 8;
    settings.ready_bytes = 4_096;
    settings.scheduled_items = 8;
    settings.scheduled_bytes = 4_096;
    settings.scheduled_horizon = Duration::from_secs(300);
    settings.concurrency = 2;
    settings.result_items = 8;
    settings.result_bytes = 4_096;
    settings.result_ttl = Duration::from_secs(30);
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
    settings.map_per_root_bytes = 16_384;
    settings.map_total_bytes = 32_768;
    settings.map_reorder_window = 4;
    settings.admission_timeout = Duration::from_secs(2);
    settings.control_timeout = Some(Duration::from_secs(2));
    settings
}

#[tokio::test(start_paused = true)]
async fn after_future_at_and_past_at_follow_instance_semantics() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let after = service
        .submit(EchoTask(vec![1]))
        .max_result(128)
        .after(Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(after.status().await.unwrap(), TaskStatus::Scheduled);
    tokio::time::advance(Duration::from_secs(9)).await;
    settle().await;
    assert_eq!(after.status().await.unwrap(), TaskStatus::Scheduled);
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(
        after.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );

    let at = service
        .submit(EchoTask(vec![2]))
        .max_result(128)
        .at(SystemTime::now() + Duration::from_secs(10))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(
        at.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![2])
    );
    let past = service
        .submit(EchoTask(vec![3]))
        .max_result(128)
        .at(SystemTime::now() - Duration::from_secs(1))
        .await
        .unwrap();
    assert_eq!(
        past.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![3])
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn scheduled_queued_running_and_linked_cancellation_reach_terminal() {
    let mut limits = settings();
    limits.concurrency = 1;
    limits.map_per_root_in_flight = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let scheduled = service
        .submit(EchoTask(vec![1]))
        .after(Duration::from_secs(100))
        .max_result(128)
        .await
        .unwrap();
    assert_eq!(scheduled.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(
        scheduled.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );

    let running = service.submit(blocked(1)).max_result(128).await.unwrap();
    wait_for(&running, TaskStatus::Running).await;
    let queued = service
        .submit(EchoTask(vec![2]))
        .max_result(128)
        .await
        .unwrap();
    assert_eq!(queued.status().await.unwrap(), TaskStatus::Queued);
    assert_eq!(queued.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(running.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(
        running.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );

    let token = CancellationToken::new();
    let linked = service
        .submit(EchoTask(vec![3]))
        .after(Duration::from_secs(100))
        .max_result(128)
        .cancellation(token.clone())
        .await
        .unwrap();
    token.cancel();
    assert_eq!(
        linked.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn panic_and_codec_are_failed_outcomes_not_lost() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<PanicTask>().unwrap();
    service.register_normal::<BadOutputTask>().unwrap();
    let panicked = service.submit(PanicTask).max_result(128).await.unwrap();
    assert_eq!(
        panicked.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Panic)
    );
    assert_eq!(panicked.status().await.unwrap(), TaskStatus::Failed);
    let codec = service.submit(BadOutputTask).max_result(128).await.unwrap();
    assert_eq!(
        codec.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Codec)
    );
    assert_ne!(codec.status().await.unwrap(), TaskStatus::Lost);
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn absolute_deadline_includes_queue_wait() {
    let mut limits = settings();
    limits.concurrency = 1;
    limits.map_per_root_in_flight = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let running = service.submit(blocked(2)).max_result(128).await.unwrap();
    wait_for(&running, TaskStatus::Running).await;
    let queued = service
        .submit(EchoTask(vec![9]))
        .max_result(128)
        .deadline(SystemTime::now() + Duration::from_secs(5))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(5)).await;
    assert_eq!(
        queued.outcome().await.unwrap().as_ref(),
        &TaskOutcome::DeadlineExceeded
    );
    assert_eq!(running.cancel().await.unwrap(), CancelOutcome::Cancelled);
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn retry_attempts_start_at_zero_and_attempt_timeout_is_bounded() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<FlakyTask>().unwrap();
    service.register_normal::<TimeoutTask>().unwrap();
    let retry = RetryPolicy::fixed(3, Duration::from_secs(1)).idempotent();
    let flaky = service
        .submit(FlakyTask { fail_before: 2 })
        .max_result(128)
        .retry(retry)
        .key("flaky-root")
        .await
        .unwrap();
    settle().await;
    tokio::time::advance(Duration::from_millis(1_250)).await;
    settle().await;
    tokio::time::advance(Duration::from_millis(1_250)).await;
    assert_eq!(
        flaky.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(2)
    );

    TIMEOUT_STARTS.store(0, Ordering::Release);
    let retry = RetryPolicy::fixed(2, Duration::ZERO)
        .with_attempt_timeout(Duration::from_secs(2))
        .idempotent();
    let timed = service
        .submit(TimeoutTask)
        .max_result(128)
        .retry(retry)
        .key("timeout-root")
        .await
        .unwrap();
    wait_for(&timed, TaskStatus::Running).await;
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert_eq!(TIMEOUT_STARTS.load(Ordering::Acquire), 2);
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        timed.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::AttemptTimeout { attempt: 1 })
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn typed_lookup_and_cloned_handles_share_one_decoded_arc_until_ttl() {
    let mut limits = settings();
    limits.result_ttl = Duration::from_secs(5);
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit(EchoTask(vec![7]))
        .max_result(128)
        .await
        .unwrap();
    let lookup = service.lookup_task::<EchoTask>(handle.id()).await.unwrap();
    let first = handle.outcome().await.unwrap();
    let second = lookup.outcome().await.unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert!(matches!(
        service.lookup_task::<PanicTask>(handle.id()).await,
        Err(TaskLookupError::TypeMismatch { .. })
    ));
    tokio::time::advance(Duration::from_secs(5)).await;
    settle().await;
    assert_eq!(handle.outcome().await, Err(ResultReadError::ResultExpired));
    assert_eq!(
        service
            .lookup_task::<EchoTask>(handle.id())
            .await
            .unwrap_err(),
        TaskLookupError::NotFound
    );
    assert_eq!(handle.status().await.unwrap(), TaskStatus::Succeeded);
    service.shutdown().await.unwrap();
}

fn blocked(id: u64) -> GateTask {
    GateTask {
        id,
        padding: Vec::new(),
        cooperative: false,
    }
}

/// `tasks.scheduling.enabled = false` 覆盖 At/After timer 与 Map/MapReduce
/// coordinator，不只是 Cron 触发归属：这三种提交必须在分配 TaskId 之前
/// fail-closed，而 `InstanceTrigger::Now` 的 Normal Task 照常接纳。
#[tokio::test(start_paused = true)]
async fn scheduling_disabled_rejects_timers_and_graph_roots_but_not_normal_now() {
    let mut disabled = settings();
    disabled.scheduling_enabled = false;
    let service = TaskService::new(disabled).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    service
        .register_normal::<support::graph::GraphChild>()
        .unwrap();
    service.register_map::<support::graph::MapPlan>().unwrap();

    assert_eq!(
        service
            .submit(EchoTask(vec![1]))
            .after(Duration::from_secs(60))
            .max_result(128)
            .await
            .unwrap_err(),
        TaskSubmitError::NoExecutor
    );
    assert_eq!(
        service
            .submit(EchoTask(vec![1]))
            .at(SystemTime::now() + Duration::from_secs(60))
            .max_result(128)
            .await
            .unwrap_err(),
        TaskSubmitError::NoExecutor
    );
    let plan = support::graph::MapPlan {
        children: vec![("one".to_owned(), support::graph::ChildBehavior::Ok(1))],
        seal: true,
        fail_mapper: false,
    };
    assert_eq!(
        service.submit(plan).max_result(512).await.unwrap_err(),
        TaskSubmitError::NoExecutor
    );

    let handle = service
        .submit(EchoTask(vec![2]))
        .max_result(128)
        .await
        .expect("scheduling 开关只拦调度面，不拦本机 Normal 执行");
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![2])
    );
    service.shutdown().await.unwrap();
}
