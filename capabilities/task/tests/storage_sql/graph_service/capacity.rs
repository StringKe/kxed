use super::super::service_support::until;
use super::super::support::DatabaseFixture;
use super::options;
use super::support::{result, single_slot, Fold, Host, Pause};
use kxed_task::storage::TaskStore;
use kxed_task::{CronSchedule, CronScheduleError, InstanceTrigger, TaskOutcome, TaskSubmitError};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

fn bounded(bytes: usize) -> kxed_task::TaskSettings {
    let mut settings = single_slot();
    settings.graph_total_bytes = bytes;
    settings.graph_per_root_bytes = bytes;
    settings.graph_child_payload_bytes = bytes;
    settings.graph_child_result_bytes = bytes;
    settings
}

#[tokio::test]
async fn graph_capacity_is_checked_before_instance_and_cron_admission() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1, bounded(1024)).await;
    assert_eq!(
        host.service
            .submit(Fold::new(1), InstanceTrigger::Now, options())
            .await
            .unwrap_err(),
        TaskSubmitError::TooLarge
    );
    assert_eq!(
        host.service
            .schedule_cron(
                Fold::new(1),
                CronSchedule::parse("* * * * * *").unwrap(),
                options()
            )
            .await
            .unwrap_err(),
        CronScheduleError::TooLarge
    );
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn coordinator_memory_is_reserved_before_claiming_another_graph() {
    let fixture = DatabaseFixture::new().await;
    let mut settings = bounded(8192);
    settings.result_items = 2;
    let host = Host::new(Arc::new(fixture.store.clone()), 1, settings).await;
    let mut waiting = Fold::new(1);
    waiting.pause = Pause::Sealed;
    let first = host
        .service
        .submit(waiting, InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| host.stages.paused.load(Ordering::Acquire) == 1).await;
    let second = host
        .service
        .submit(Fold::new(1), InstanceTrigger::Now, options())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(fixture
        .store
        .inspect(second.id())
        .await
        .unwrap()
        .unwrap()
        .lease
        .is_none());
    assert_eq!(host.stages.maps.load(Ordering::Acquire), 1);
    first.cancel().await.unwrap();
    assert!(matches!(
        result(&second).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_process_without_scheduling_admits_graphs_for_another_process_to_coordinate() {
    let fixture = DatabaseFixture::new().await;
    let mut settings = single_slot();
    settings.scheduling_enabled = false;
    let producer = Host::new(Arc::new(fixture.store.clone()), 1, settings).await;
    let task = producer
        .service
        .submit(Fold::new(1), InstanceTrigger::Now, options())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(producer.stages.maps.load(Ordering::Acquire), 0);
    assert!(fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .unwrap()
        .lease
        .is_none());
    producer.service.shutdown().await.unwrap();
    let executor = Host::new(Arc::new(fixture.reconnect().await), 2, single_slot()).await;
    assert!(matches!(
        result(&task).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    executor.service.shutdown().await.unwrap();
}
