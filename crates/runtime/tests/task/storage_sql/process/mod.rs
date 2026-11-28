mod checkpoint;
mod cron;
mod exclusive;
mod graph;
mod graph_task;
mod lost;
mod remote;
mod within;
mod worker;

use super::service_support::{settings, settled, until};
use super::support::DatabaseFixture;
use kxed_runtime::task::{TaskOutcome, TaskService};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use worker::{ProcessTask, Worker};

async fn fault_recovery(signal: &str) {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let producer = TaskService::with_storage(
        settings(),
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    producer.register_normal::<ProcessTask>().unwrap();
    let delay = Duration::from_millis(500);
    let task = producer
        .submit(ProcessTask {
            delay_ms: delay.as_millis() as u64,
        })
        .max_result(128)
        .after(Duration::from_millis(300))
        .await
        .unwrap();
    producer.shutdown().await.unwrap();
    let mut first = Worker::start(&fixture, directory.path(), 1).await;
    until(|| first.log().contains(&format!("started:{}", task.id()))).await;
    let started_at = tokio::time::Instant::now();
    if signal == "-STOP" {
        first.pause(&fixture).await;
    } else {
        first.signal(signal);
    }
    let second = Worker::start_survivor(&fixture, directory.path(), 2).await;
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(2));
    assert!(second.log().contains(&format!("finished:{}", task.id())));
    if signal == "-STOP" {
        // 业务 sleep 已到期后再恢复：恢复后的进程若还 poll 被接管的 future，它必定写下 finished。
        tokio::time::sleep_until(started_at + delay).await;
        first.resume().await;
        assert!(first.child.try_wait().unwrap().is_none());
    }
    assert!(
        !first.log().contains("finished:"),
        "expired owner polled its business future after takeover"
    );
    assert_eq!(task.outcome().await.unwrap().as_ref(), outcome.as_ref());
}

#[tokio::test]
async fn sigkill_owner_is_recovered_by_an_independent_process() {
    fault_recovery("-KILL").await;
}

#[tokio::test]
async fn sigstop_owner_cannot_resume_business_effects_after_lease_takeover() {
    fault_recovery("-STOP").await;
}

#[tokio::test]
async fn extra_processes_claim_pending_work_without_changing_the_task_api() {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let producer = TaskService::with_storage(
        settings(),
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    producer.register_normal::<ProcessTask>().unwrap();
    let mut tasks = Vec::new();
    for _ in 0..12 {
        tasks.push(
            producer
                .submit(ProcessTask { delay_ms: 200 })
                .max_result(128)
                .after(Duration::from_secs(2))
                .await
                .unwrap(),
        );
    }
    producer.shutdown().await.unwrap();
    let first = Worker::start(&fixture, directory.path(), 1).await;
    let second = Worker::start(&fixture, directory.path(), 2).await;
    let mut executors = HashSet::new();
    for task in tasks {
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
            .await
            .unwrap()
            .unwrap();
        let TaskOutcome::Succeeded(host) = outcome.as_ref() else {
            panic!("unexpected task outcome: {outcome:?}");
        };
        executors.insert(*host);
    }
    assert_eq!(executors, HashSet::from([1, 2]));
    assert_eq!(
        first.log().matches("finished:").count() + second.log().matches("finished:").count(),
        12
    );
}
