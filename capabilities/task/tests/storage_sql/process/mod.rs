mod cron;
mod graph;
mod graph_task;
mod remote;
mod worker;

use super::service_support::{options, settings, settled, until};
use super::support::DatabaseFixture;
use kxed_task::{TaskOutcome, TaskService};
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
    let task = producer
        .submit_after(
            ProcessTask { delay_millis: 500 },
            Duration::from_millis(300),
            options(),
        )
        .await
        .unwrap();
    producer.shutdown().await.unwrap();
    let mut first = Worker::start(&fixture, directory.path(), 1).await;
    until(|| first.log().contains(&format!("started:{}", task.id()))).await;
    if signal == "-STOP" {
        first.pause(&fixture).await;
    } else {
        first.signal(signal);
    }
    let second = Worker::start(&fixture, directory.path(), 2).await;
    let outcome = tokio::time::timeout(Duration::from_secs(10), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(2));
    assert!(second.log().contains(&format!("finished:{}", task.id())));
    if signal == "-STOP" {
        first.signal("-CONT");
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert!(first.child.try_wait().unwrap().is_none());
    }
    assert!(
        !first.log().contains("finished:"),
        "expired owner polled its business future after takeover"
    );
    assert_eq!(task.result().await.unwrap().as_ref(), outcome.as_ref());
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
async fn a_task_that_keeps_killing_its_owner_settles_lost_after_bounded_takeovers() {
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
    let task = producer
        .submit_after(
            ProcessTask {
                delay_millis: 5_000,
            },
            Duration::from_millis(300),
            options(),
        )
        .await
        .unwrap();
    producer.shutdown().await.unwrap();
    let started = format!("started:{}", task.id());
    for host in 1..=3 {
        let mut owner = Worker::start(&fixture, directory.path(), host).await;
        tokio::time::timeout(Duration::from_secs(10), async {
            while !owner.log().contains(&started) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        owner.signal("-KILL");
    }
    // 最后一个 owner 在本进程内，才能读到它的终态计数；它没有 HostState，越界再跑 handler 会 panic 而不是结算为 Lost。
    let last = TaskService::with_storage(
        settings(),
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    last.register_normal::<ProcessTask>().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(10), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Lost);
    let lost = "kxed_task_terminal_total{mode=\"normal\",status=\"lost\"} 1";
    until(|| last.render_metrics().lines().any(|line| line == lost)).await;
    last.shutdown().await.unwrap();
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
                .submit_after(
                    ProcessTask { delay_millis: 200 },
                    Duration::from_secs(2),
                    options(),
                )
                .await
                .unwrap(),
        );
    }
    producer.shutdown().await.unwrap();
    let first = Worker::start(&fixture, directory.path(), 1).await;
    let second = Worker::start(&fixture, directory.path(), 2).await;
    let mut executors = HashSet::new();
    for task in tasks {
        let outcome = tokio::time::timeout(Duration::from_secs(10), settled(&task))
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
