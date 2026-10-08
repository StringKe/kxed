use super::worker::{ProcessTask, Worker};
use crate::cron_service::{future_once, wait_occurrences};
use crate::service_support::{options, settings, settled, until};
use crate::support::DatabaseFixture;
use kxed_task::storage::CronStore;
use kxed_task::{CronOccurrenceCursor, TaskOutcome, TaskService};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

async fn producer(fixture: &DatabaseFixture) -> TaskService {
    let mut settings = settings();
    settings.scheduling_enabled = false;
    let service = TaskService::with_storage(
        settings,
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    service.register_normal::<ProcessTask>().unwrap();
    service
}

#[tokio::test]
async fn killed_cron_executor_recovers_the_same_occurrence_without_recreating_it() {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let producer = producer(&fixture).await;
    let plan = producer
        .schedule_cron(
            ProcessTask { delay_millis: 700 },
            future_once(&fixture).await,
            options(),
        )
        .await
        .unwrap();
    producer.shutdown().await.unwrap();
    let mut first = Worker::start(&fixture, directory.path(), 1).await;
    let occurrences = wait_occurrences(&plan, 1).await;
    let task = occurrences[0].handle();
    until(|| first.log().contains(&format!("started:{}", task.id()))).await;
    first.signal("-KILL");
    let second = Worker::start(&fixture, directory.path(), 2).await;
    let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded(2));
    assert!(!first.log().contains("finished:"));
    assert_eq!(
        second
            .log()
            .matches(&format!("finished:{}", task.id()))
            .count(),
        1
    );
    assert_eq!(
        plan.occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        fixture
            .store
            .get_cron(plan.id())
            .await
            .unwrap()
            .unwrap()
            .next_due_unix_millis,
        None
    );
}

#[tokio::test]
async fn another_process_triggers_a_stopped_schedulers_plan_without_duplicates_on_resume() {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let producer = producer(&fixture).await;
    let plan = producer
        .schedule_cron(
            ProcessTask { delay_millis: 10 },
            future_once(&fixture).await,
            options(),
        )
        .await
        .unwrap();
    let due = fixture
        .store
        .get_cron(plan.id())
        .await
        .unwrap()
        .unwrap()
        .next_due_unix_millis
        .unwrap();
    producer.shutdown().await.unwrap();
    let mut first = Worker::start(&fixture, directory.path(), 1).await;
    first.pause(&fixture).await;
    let now = fixture.store.clock_unix_millis().await.unwrap();
    tokio::time::sleep(Duration::from_millis((due + 50 - now).max(0) as u64)).await;
    let second = Worker::start(&fixture, directory.path(), 2).await;
    let occurrences = wait_occurrences(&plan, 1).await;
    let task = occurrences[0].handle();
    let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded(2));
    first.signal("-CONT");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(first.child.try_wait().unwrap().is_none());
    assert!(!first.log().contains("started:"));
    assert_eq!(second.log().matches("finished:").count(), 1);
    assert_eq!(
        plan.occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn multiple_processes_trigger_shared_schedules_once_and_distribute_their_tasks() {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let producer = producer(&fixture).await;
    let expression = future_once(&fixture).await;
    let mut schedules = Vec::new();
    for index in 0..12 {
        schedules.push(
            producer
                .schedule_cron(
                    ProcessTask {
                        delay_millis: 200 + index,
                    },
                    expression.clone(),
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
    for schedule in schedules {
        let records = wait_occurrences(&schedule, 1).await;
        assert_eq!(records.len(), 1);
        let result = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            settled(records[0].handle()),
        )
        .await
        .unwrap()
        .unwrap();
        let TaskOutcome::Succeeded(host) = result.as_ref() else {
            panic!("{result:?}");
        };
        executors.insert(*host);
    }
    assert_eq!(executors, HashSet::from([1, 2]));
    assert_eq!(
        first.log().matches("finished:").count() + second.log().matches("finished:").count(),
        12
    );
}
