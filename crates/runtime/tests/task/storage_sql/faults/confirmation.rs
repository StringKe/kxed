use super::super::service_support::{settings, settled, until, Host, Probe, EVENT_LIMIT};
use super::super::support::{wake_driven, DatabaseFixture};
use super::FaultStore;
use kxed_runtime::task::storage::TaskStoreError;
use kxed_runtime::task::{TaskControlError, TaskOutcome, TaskStatus, TaskSubmitError};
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
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)) = error else {
        panic!("{error}");
    };
    let task = host.service.lookup_task::<Probe>(id).await.unwrap();
    let result = tokio::time::timeout(EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert!(Arc::ptr_eq(&result, &task.clone().outcome().await.unwrap()));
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
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| store.finish_calls.load(Ordering::Acquire) > 0).await;
    let renewed = store.confirmed_renewals.load(Ordering::Acquire);
    assert_eq!(task.status().await.unwrap(), TaskStatus::Running);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), task.outcome())
            .await
            .is_err()
    );
    assert_eq!(
        host.service.drain_for(Duration::from_millis(50)).await,
        Err(TaskControlError::Timeout)
    );
    // 续租间隔是租期的三分之一：存储确认了三次续租，原租期已过而记录仍归本机。
    until(|| store.confirmed_renewals.load(Ordering::Acquire) >= renewed + 3).await;
    let failed_finish = "kxed_task_storage_error_total{operation=\"finish\"} 0\n";
    until(|| !host.service.render_metrics().contains(failed_finish)).await;
    assert_eq!(task.status().await.unwrap(), TaskStatus::Running);
    store.block_finish.store(false, Ordering::Release);
    let metrics = host.service.render_metrics();
    assert!(metrics.contains("kxed_task_storage_error_total{operation=\"finish\"}"));
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&task))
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
    let host = Host::with_settings(store.clone(), 1, wake_driven(settings())).await;
    let task = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| store.finish_calls.load(Ordering::Acquire) > 0).await;
    store.block_finish.store(false, Ordering::Release);
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&task))
            .await
            .expect("finish 超时后必须短退避重试，不能等待 idle poll")
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    assert!(store.finish_calls.load(Ordering::Acquire) >= 2);
    host.service.shutdown().await.unwrap();
}
