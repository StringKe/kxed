use super::super::service_support::{options, settings, settled, until, Host, Probe};
use super::super::support::DatabaseFixture;
use super::FaultStore;
use kxed_task::storage::TaskStoreError;
use kxed_task::{InstanceTrigger, TaskControlError, TaskOutcome, TaskStatus, TaskSubmitError};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn an_unknown_admission_reply_keeps_the_durable_identifier_queryable() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_admission_reply.store(true, Ordering::Release);
    let host = Host::new(store, 1).await;
    let error = host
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
        .unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)) = error else {
        panic!("{error}");
    };
    let task = host.service.lookup::<Probe>(id).await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert!(Arc::ptr_eq(&result, &task.clone().result().await.unwrap()));
    assert_eq!(host.state.finished.load(Ordering::Acquire), 1);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn result_and_drain_wait_for_database_confirmation_while_renewing_the_lease() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.block_finish.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let task = host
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
    until(|| store.finish_calls.load(Ordering::Acquire) > 0).await;
    assert_eq!(task.status().await.unwrap(), TaskStatus::Running);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), task.result())
            .await
            .is_err()
    );
    assert_eq!(
        host.service.drain_for(Duration::from_millis(50)).await,
        Err(TaskControlError::Timeout)
    );
    tokio::time::sleep(Duration::from_millis(1800)).await;
    assert_eq!(task.status().await.unwrap(), TaskStatus::Running);
    store.block_finish.store(false, Ordering::Release);
    let metrics = host.service.render_metrics();
    assert!(metrics.contains("kxed_task_storage_errors_total{operation=\"finish\"}"));
    assert!(!metrics.contains("kxed_task_storage_errors_total{operation=\"finish\"} 0\n"));
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    host.service
        .drain_for(Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(host.state.finished.load(Ordering::Acquire), 1);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_timed_out_finish_retries_before_the_next_idle_poll() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.block_finish.store(true, Ordering::Release);
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(30);
    config.storage_poll_interval = Some(Duration::from_secs(5));
    let host = Host::with_settings(store.clone(), 1, config).await;
    let task = host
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
    until(|| store.finish_calls.load(Ordering::Acquire) > 0).await;
    store.block_finish.store(false, Ordering::Release);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), settled(&task))
            .await
            .expect("finish 超时后必须短退避重试，不能等待 5 秒 idle poll")
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    assert!(store.finish_calls.load(Ordering::Acquire) >= 2);
    host.service.shutdown().await.unwrap();
}
