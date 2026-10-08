use crate::support;

use kxed_task::{
    CancelOutcome, IdempotencyKey, InstanceTrigger, MapReport, RetryPolicy, TaskFailure,
    TaskOptions, TaskOutcome, TaskService, TaskSettings, TaskStatus,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};
use support::graph::{
    ChildBehavior, CountingChild, DuplicateMap, GraphChild, MapPlan, ReducePlan, ReduceSummary,
    CHILD_SERIALIZATIONS, DUPLICATE_RESULT, REDUCE_CALLS, REDUCE_TEST,
};
use support::{gate, settle, wait_for};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 16;
    settings.ready_bytes = 32_768;
    settings.scheduled_items = 16;
    settings.scheduled_bytes = 32_768;
    settings.scheduled_horizon = Duration::from_secs(300);
    settings.running_concurrency = 4;
    settings.result_items = 16;
    settings.result_bytes = 32_768;
    settings.result_ttl = Duration::from_secs(30);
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

fn options(bytes: usize) -> TaskOptions {
    TaskOptions::default().with_max_result(bytes)
}

fn register_map(service: &TaskService) {
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<MapPlan>().unwrap();
}

fn register_reduce(service: &TaskService) {
    service.register_normal::<GraphChild>().unwrap();
    service.register_map_reduce::<ReducePlan>().unwrap();
}

fn plan(children: Vec<(&str, ChildBehavior)>) -> MapPlan {
    MapPlan {
        children: children
            .into_iter()
            .map(|(key, behavior)| (key.to_owned(), behavior))
            .collect(),
        seal: true,
        fail_mapper: false,
    }
}

#[tokio::test(start_paused = true)]
async fn empty_and_all_success_map_settle_with_exact_reports() {
    let service = TaskService::new(settings()).unwrap();
    register_map(&service);
    let empty = service
        .submit(plan(vec![]), InstanceTrigger::Now, options(512))
        .await
        .unwrap();
    assert_eq!(
        empty.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(MapReport::default())
    );
    let all = service
        .submit(
            plan(vec![
                ("a", ChildBehavior::Ok(1)),
                ("b", ChildBehavior::Ok(2)),
            ]),
            InstanceTrigger::Now,
            options(512),
        )
        .await
        .unwrap();
    let report = MapReport::checked(2, 0, 0, 0, 0, 0, 2).unwrap();
    assert_eq!(
        all.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(report)
    );
    service.shutdown().await.unwrap();
}

/// 混合终态还要把 failed 拆成两桶：业务 `Err(E)` 记 `failed_business`，
/// panic/超时/编解码这类执行侧故障记 `failed_transport`，两者之和等于 `failed`。
#[tokio::test(start_paused = true)]
async fn mixed_map_is_children_failure_and_counts_every_terminal() {
    let service = TaskService::new(settings()).unwrap();
    register_map(&service);
    let handle = service
        .submit(
            plan(vec![
                ("ok", ChildBehavior::Ok(1)),
                ("business", ChildBehavior::Err),
                ("panic", ChildBehavior::Panic),
            ]),
            InstanceTrigger::Now,
            options(512),
        )
        .await
        .unwrap();
    let report = MapReport::checked(1, 1, 1, 0, 0, 0, 3).unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Children { report })
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn map_reduce_runs_once_for_empty_and_mixed_children_in_ordinal_order() {
    let _serial = REDUCE_TEST.lock().await;
    REDUCE_CALLS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    register_reduce(&service);
    let empty = service
        .submit(
            ReducePlan {
                children: vec![],
                seal: true,
                fail_mapper: false,
            },
            InstanceTrigger::Now,
            options(4_096),
        )
        .await
        .unwrap();
    assert_eq!(
        empty.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(ReduceSummary {
            keys: vec![],
            states: vec![],
        })
    );
    let mixed = service
        .submit(
            ReducePlan {
                children: vec![
                    ("first".to_owned(), ChildBehavior::Gate(91, 1)),
                    ("second".to_owned(), ChildBehavior::Err),
                    ("third".to_owned(), ChildBehavior::Panic),
                ],
                seal: true,
                fail_mapper: false,
            },
            InstanceTrigger::Now,
            options(4_096),
        )
        .await
        .unwrap();
    wait_for(&mixed, TaskStatus::WaitingChildren).await;
    settle().await;
    gate(91).notify_waiters();
    assert_eq!(
        mixed.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(ReduceSummary {
            keys: vec!["first".to_owned(), "second".to_owned(), "third".to_owned()],
            states: vec!["ok".to_owned(), "failed".to_owned(), "failed".to_owned()],
        })
    );
    assert_eq!(REDUCE_CALLS.load(Ordering::Acquire), 2);
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn mapper_must_seal_and_mapper_failure_never_reduces() {
    let _serial = REDUCE_TEST.lock().await;
    REDUCE_CALLS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<MapPlan>().unwrap();
    service.register_map_reduce::<ReducePlan>().unwrap();
    let unsealed = service
        .submit(
            MapPlan {
                children: vec![],
                seal: false,
                fail_mapper: false,
            },
            InstanceTrigger::Now,
            options(512),
        )
        .await
        .unwrap();
    assert_eq!(
        unsealed.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::MapNotSealed)
    );
    let failed = service
        .submit(
            ReducePlan {
                children: vec![],
                seal: true,
                fail_mapper: true,
            },
            InstanceTrigger::Now,
            options(4_096),
        )
        .await
        .unwrap();
    assert_eq!(
        failed.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Map("mapper-error".to_owned()))
    );
    assert_eq!(REDUCE_CALLS.load(Ordering::Acquire), 0);
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn duplicate_key_is_rejected_before_second_child_serialization() {
    CHILD_SERIALIZATIONS.store(0, Ordering::Release);
    DUPLICATE_RESULT.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<CountingChild>().unwrap();
    service.register_map::<DuplicateMap>().unwrap();
    let handle = service
        .submit(DuplicateMap, InstanceTrigger::Now, options(512))
        .await
        .unwrap();
    let report = MapReport::checked(1, 0, 0, 0, 0, 0, 1).unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(report)
    );
    assert_eq!(CHILD_SERIALIZATIONS.load(Ordering::Acquire), 1);
    assert_eq!(DUPLICATE_RESULT.load(Ordering::Acquire), 1);
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn first_child_retry_unblocks_the_bounded_ordinal_window() {
    let service = TaskService::new(settings()).unwrap();
    register_map(&service);
    let retry = RetryPolicy::fixed(2, Duration::from_secs(1))
        .unwrap()
        .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
        .unwrap();
    let task_options = options(512)
        .with_retry(retry)
        .with_idempotency_key(IdempotencyKey::new("graph-retry").unwrap());
    let handle = service
        .submit(
            plan(vec![
                ("first", ChildBehavior::FailFirst(1)),
                ("second", ChildBehavior::Ok(2)),
                ("third", ChildBehavior::Ok(3)),
            ]),
            InstanceTrigger::Now,
            task_options,
        )
        .await
        .unwrap();
    settle().await;
    tokio::time::advance(Duration::from_millis(1_250)).await;
    let report = MapReport::checked(3, 0, 0, 0, 0, 0, 4).unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(report)
    );
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_permanent_child_error_is_not_retried() {
    let service = TaskService::new(settings()).unwrap();
    register_map(&service);
    let retry = RetryPolicy::fixed(3, Duration::ZERO)
        .unwrap()
        .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
        .unwrap();
    let task_options = options(512)
        .with_retry(retry)
        .with_idempotency_key(IdempotencyKey::new("graph-permanent").unwrap());
    let children = vec![
        ("bad", ChildBehavior::Permanent),
        ("ok", ChildBehavior::Ok(1)),
    ];
    let handle = service
        .submit(plan(children), InstanceTrigger::Now, task_options)
        .await
        .unwrap();
    let report = MapReport::checked(1, 1, 0, 0, 0, 0, 2).unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Children { report })
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn graph_cancel_and_deadline_are_single_terminal_winners_with_late_children() {
    let service = TaskService::new(settings()).unwrap();
    register_map(&service);
    let cancelled = service
        .submit(
            plan(vec![("wait", ChildBehavior::Gate(92, 1))]),
            InstanceTrigger::Now,
            options(512),
        )
        .await
        .unwrap();
    wait_for(&cancelled, TaskStatus::WaitingChildren).await;
    assert_eq!(cancelled.cancel().await.unwrap(), CancelOutcome::Cancelled);
    gate(92).notify_waiters();
    settle().await;
    assert_eq!(
        cancelled.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    let deadline = service
        .submit(
            plan(vec![("wait", ChildBehavior::Gate(93, 1))]),
            InstanceTrigger::Now,
            options(512).with_deadline(SystemTime::now() + Duration::from_secs(5)),
        )
        .await
        .unwrap();
    wait_for(&deadline, TaskStatus::WaitingChildren).await;
    tokio::time::advance(Duration::from_secs(5)).await;
    assert_eq!(
        deadline.result().await.unwrap().as_ref(),
        &TaskOutcome::DeadlineExceeded
    );
    gate(93).notify_waiters();
    settle().await;
    assert_eq!(
        deadline.status().await.unwrap(),
        TaskStatus::DeadlineExceeded
    );
    service.shutdown().await.unwrap();
}
