use super::{options, until, DatabaseFixture, FaultStore, Host, Probe};
use crate::service_support::settled;
use kxed_task::storage::TaskStoreError;
use kxed_task::{CancellationToken, TaskOutcome, TaskSubmitError};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn an_unknown_admission_does_not_lose_its_linked_cancellation() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_admission_reply.store(true, Ordering::Release);
    let host = Host::new(store, 1).await;
    let token = CancellationToken::new();
    let error = host
        .service
        .submit_after(
            Probe {
                wait: false,
                failures: 0,
            },
            Duration::from_secs(60),
            options().with_cancellation(token.clone()),
        )
        .await
        .unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)) = error else {
        panic!("{error}");
    };
    token.cancel();
    let handle = host.service.lookup::<Probe>(id).await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), settled(&handle))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    assert!(host.state.attempts.lock().unwrap().is_empty());
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn abandoning_the_submission_future_does_not_abandon_the_link() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.hold_admission_reply.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let token = CancellationToken::new();
    let service = host.service.clone();
    let pending_token = token.clone();
    let submit = tokio::spawn(async move {
        service
            .submit_after(
                Probe {
                    wait: false,
                    failures: 0,
                },
                Duration::from_secs(60),
                options().with_cancellation(pending_token),
            )
            .await
    });
    until(|| store.admitted.lock().unwrap().is_some()).await;
    let id = store.admitted.lock().unwrap().unwrap();
    submit.abort();
    assert!(submit.await.unwrap_err().is_cancelled());
    token.cancel();
    let handle = host.service.lookup::<Probe>(id).await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), settled(&handle))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn transient_cancellation_failure_and_lost_reply_are_retried() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.block_cancel.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let token = CancellationToken::new();
    let handle = host
        .service
        .submit_after(
            Probe {
                wait: false,
                failures: 0,
            },
            Duration::from_secs(60),
            options().with_cancellation(token.clone()),
        )
        .await
        .unwrap();
    token.cancel();
    until(|| store.cancel_calls.load(Ordering::Acquire) >= 2).await;
    store.lose_cancel_reply.store(true, Ordering::Release);
    store.block_cancel.store(false, Ordering::Release);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), settled(&handle))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    until(|| store.cancel_calls.load(Ordering::Acquire) >= 4).await;
    let metric = host.service.render_metrics();
    let errors: u64 = metric
        .lines()
        .find_map(|line| line.strip_prefix("kxed_task_storage_errors_total{operation=\"cancel\"} "))
        .unwrap()
        .parse()
        .unwrap();
    assert!(errors >= 3);
    host.service.shutdown().await.unwrap();
}
