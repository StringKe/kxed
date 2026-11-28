use super::super::cron_service::{future_once, wait_occurrences};
use super::super::support::DatabaseFixture;
use super::support::{result, single_slot, Fold, Host, Pause};
use kxed_runtime::task::{TaskOrigin, TaskOutcome};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn delayed_graph_and_cron_graph_use_the_same_durable_execution_path() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    let delayed = first
        .service
        .submit(Fold::new(2))
        .max_result(512)
        .after(Duration::from_millis(300))
        .await
        .unwrap();
    let schedule = first
        .service
        .schedule_cron(future_once(&fixture).await, Fold::new(2))
        .await
        .unwrap();
    first.service.shutdown().await.unwrap();
    let second = Host::new(Arc::new(fixture.reconnect().await), 2, single_slot()).await;
    assert!(matches!(
        result(&delayed).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    let schedule = second
        .service
        .lookup_cron::<Fold>(schedule.id())
        .await
        .unwrap();
    let occurrences = wait_occurrences(&schedule, 1).await;
    assert!(matches!(
        result(occurrences[0].handle()).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    let origins = second.children.origins.lock().unwrap().clone();
    assert_eq!(
        origins
            .iter()
            .filter(|origin| **origin == TaskOrigin::Cron(occurrences[0].occurrence_id()))
            .count(),
        2
    );
    second.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_mapping_deadline_closes_the_graph_and_releases_the_execution_slot() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    let mut task = Fold::new(2);
    task.pause = Pause::Sealed;
    let expired = host
        .service
        .submit(task)
        .max_result(512)
        .timeout(Duration::from_millis(300))
        .await
        .unwrap();
    assert_eq!(
        result(&expired).await.as_ref(),
        &TaskOutcome::DeadlineExceeded
    );
    let next = host
        .service
        .submit(Fold::new(1))
        .max_result(512)
        .await
        .unwrap();
    assert!(matches!(
        result(&next).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    host.service.shutdown().await.unwrap();
}
