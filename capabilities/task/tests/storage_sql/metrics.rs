use super::service_support::{options, settled, Host, Probe};
use super::support::DatabaseFixture;
use kxed_task::{CancelOutcome, InstanceTrigger, TaskOutcome, TaskStatus};
use std::sync::Arc;
use std::time::Duration;

#[path = "../support/panics.rs"]
mod panics;

#[tokio::test]
async fn durable_handler_and_graph_panics_count_each_attempt_without_poisoning_the_scheduler() {
    let fixture = DatabaseFixture::new().await;
    let service = kxed_task::TaskService::with_storage(
        super::service_support::settings(),
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    panics::verify(&service).await;
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn durable_cancel_metrics_count_replies_without_shutdown_cleanup() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 7).await;
    let delayed = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::after(Duration::from_secs(60)).unwrap(),
            options(),
        )
        .await
        .unwrap();
    assert_eq!(delayed.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(delayed.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(
        delayed.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );

    let completed = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    assert_eq!(
        settled(&completed).await.unwrap().as_ref(),
        &TaskOutcome::Succeeded((7, 0))
    );
    assert_eq!(
        completed.cancel().await.unwrap(),
        CancelOutcome::TooLate {
            status: TaskStatus::Succeeded
        }
    );
    host.service.shutdown().await.unwrap();
    let metrics = host.service.render_metrics();
    assert!(metrics
        .lines()
        .any(|line| line == "kxed_task_cancel_total{outcome=\"cancelled\"} 2"));
    assert!(metrics
        .lines()
        .any(|line| line == "kxed_task_cancel_total{outcome=\"too_late\"} 1"));
    assert!(metrics
        .lines()
        .any(|line| line == "kxed_task_result_read_total{outcome=\"ok\"} 2"));
}
