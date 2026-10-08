use super::worker::{ProcessTask, Worker};
use crate::faults::FaultStore;
use crate::service_support::{options, settings, settled, until};
use crate::support::DatabaseFixture;
use kxed_task::storage::TaskStore;
use kxed_task::{TaskHandle, TaskOutcome, TaskService};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// 每个 owner 进程都在 handler 开始后被 SIGKILL，三次之后记录已用完接管次数。
async fn exhaust_takeovers(fixture: &DatabaseFixture) -> TaskHandle<ProcessTask> {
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
        let mut owner = Worker::start(fixture, directory.path(), host).await;
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while !owner.log().contains(&started) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        owner.signal("-KILL");
    }
    task
}

// 最后一个 owner 在本进程内，才能读到它的计数；它没有 HostState，越界再跑 handler 会 panic 而不是结算为 Lost。
#[tokio::test]
async fn a_task_that_keeps_killing_its_owner_settles_lost_after_bounded_takeovers() {
    let fixture = DatabaseFixture::new().await;
    let task = exhaust_takeovers(&fixture).await;
    let last = TaskService::with_storage(
        settings(),
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    last.register_normal::<ProcessTask>().unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Lost);
    let lost = "kxed_task_terminal_total{mode=\"normal\",status=\"lost\"} 1";
    until(|| last.render_metrics().lines().any(|line| line == lost)).await;
    last.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_lost_settlement_rejected_as_corrupt_holds_the_lease_and_counts_the_record() {
    let fixture = DatabaseFixture::new().await;
    let task = exhaust_takeovers(&fixture).await;
    let store = FaultStore::new(fixture.store.clone());
    store.corrupt_finish.store(true, Ordering::Release);
    let last = TaskService::with_storage(settings(), Default::default(), store.clone())
        .await
        .unwrap();
    last.register_normal::<ProcessTask>().unwrap();
    let record = "kxed_task_storage_errors_total{operation=\"record\"} 1";
    until(|| last.render_metrics().lines().any(|line| line == record)).await;
    assert_eq!(store.finish_calls.load(Ordering::Acquire), 1);
    let held = fixture.store.get(task.id()).await.unwrap().unwrap();
    assert!(!held.status.is_terminal());
    assert!(held.lease.is_some());
    last.shutdown().await.unwrap();
}
