use super::service_support::{Host, Probe, settings, settled, until};
use super::support::{DatabaseFixture, retry_checkpoint, retrying};
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{CancelOutcome, RetryPolicy, TaskOutcome, TaskStatus, TaskSubmitError};
use std::future::IntoFuture;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[tokio::test]
async fn scheduled_task_and_result_survive_service_and_connection_replacement() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let handle = first
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .after(Duration::from_millis(300))
        .await
        .unwrap();
    let id = handle.id();
    first.service.shutdown().await.unwrap();
    assert_eq!(handle.status().await.unwrap(), TaskStatus::Scheduled);
    let second = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    let recovered = second.service.lookup_task::<Probe>(id).await.unwrap();
    let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&recovered))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    assert!(first.state.attempts.lock().unwrap().is_empty());
    second.service.shutdown().await.unwrap();
    let third = Host::new(Arc::new(fixture.reconnect().await), 3).await;
    assert_eq!(
        third
            .service
            .lookup_task::<Probe>(id)
            .await
            .unwrap()
            .outcome()
            .await
            .unwrap()
            .as_ref(),
        result.as_ref()
    );
    assert!(third.state.attempts.lock().unwrap().is_empty());
    third.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn retry_checkpoint_retains_attempt_and_backoff_after_shutdown() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let task = first
        .service
        .submit(Probe {
            wait: false,
            failures: 1,
        })
        .max_result(128)
        .key("retry")
        .retry(RetryPolicy::fixed(2, Duration::from_millis(900)).idempotent())
        .await
        .unwrap();
    let due = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let record = fixture.store.get(task.id()).await.unwrap().unwrap();
            if record.status == TaskStatus::Scheduled {
                break record.admission.due_unix_ms;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    first.service.shutdown().await.unwrap();
    assert!(
        !fixture
            .store
            .inspect(task.id())
            .await
            .unwrap()
            .found()
            .unwrap()
            .status
            .is_terminal()
    );
    let second = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(second.state.attempts.lock().unwrap().is_empty());
    let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((2, 1)));
    assert!(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
            >= due
    );
    assert_eq!(*first.state.attempts.lock().unwrap(), vec![0]);
    assert_eq!(*second.state.attempts.lock().unwrap(), vec![1]);
    second.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn shutdown_interrupting_a_running_attempt_hands_the_same_attempt_to_the_next_owner() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let task = first
        .service
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| !first.state.attempts.lock().unwrap().is_empty()).await;
    first.service.shutdown().await.unwrap();
    let second = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    second.state.gate.add_permits(1);
    let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    assert_eq!(*second.state.attempts.lock().unwrap(), vec![0]);
    second.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn shutdown_releases_the_lease_of_a_task_waiting_for_retry() {
    let fixture = DatabaseFixture::new().await;
    let mut settings = settings();
    settings.storage_lease_duration = Duration::from_secs(30);
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, settings).await;
    let task = retrying(
        host.service.submit(Probe {
            wait: false,
            failures: 1,
        }),
        "release",
        Duration::from_secs(30),
    )
    .await
    .unwrap();
    retry_checkpoint(&fixture.store, task.id()).await;
    host.service.shutdown().await.unwrap();
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert!(!record.status.is_terminal());
    assert!(record.lease.is_none());
}

#[tokio::test]
async fn another_instance_can_cancel_and_the_owner_drops_its_handler() {
    let fixture = DatabaseFixture::new().await;
    let owner = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let task = owner
        .service
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| !owner.state.attempts.lock().unwrap().is_empty()).await;
    let follower = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    let remote = follower
        .service
        .lookup_task::<Probe>(task.id())
        .await
        .unwrap();
    assert_eq!(remote.cancel().await.unwrap(), CancelOutcome::Cancelled);
    until(|| owner.state.dropped.load(Ordering::Acquire) == 1).await;
    owner.state.gate.add_permits(1);
    assert_eq!(
        task.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    assert_eq!(owner.state.finished.load(Ordering::Acquire), 0);
    owner.service.shutdown().await.unwrap();
    follower.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn idempotency_is_shared_between_admitting_instances_and_survives_completion() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let second = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    let same = |host: &Host, failures: u32| {
        host.service
            .submit(Probe {
                wait: false,
                failures,
            })
            .max_result(128)
            .key("same")
            .into_future()
    };
    let (one, two) = tokio::join!(same(&first, 0), same(&second, 0));
    let (one, two) = (one.unwrap(), two.unwrap());
    assert_eq!(one.id(), two.id());
    let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&one))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(two.outcome().await.unwrap().as_ref(), result.as_ref());
    let duplicate = same(&first, 0).await.unwrap();
    assert_eq!(duplicate.id(), one.id());
    assert_eq!(
        same(&first, 1).await.unwrap_err(),
        TaskSubmitError::IdempotencyConflict
    );
    assert_eq!(
        first.state.finished.load(Ordering::Acquire)
            + second.state.finished.load(Ordering::Acquire),
        1
    );
    first.service.shutdown().await.unwrap();
    second.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn durable_completion_releases_local_result_capacity_before_database_retention() {
    let fixture = DatabaseFixture::new().await;
    let mut settings = settings();
    settings.result_items = 1;
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, settings).await;
    for _ in 0..3 {
        let task = host
            .service
            .submit(Probe {
                wait: false,
                failures: 0,
            })
            .max_result(128)
            .await
            .unwrap();
        assert_eq!(
            tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            &TaskOutcome::Succeeded((1, 0))
        );
    }
    assert_eq!(host.state.finished.load(Ordering::Acquire), 3);
    host.service.shutdown().await.unwrap();
}
