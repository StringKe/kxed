use super::service_support::{settings, settled, until, Host, Probe, STORAGE_SETTLE};
use super::support::{DatabaseFixture, UNTESTED_DEADLINE};
use kxed_runtime::task::{
    CancellationToken, QueueSettings, TaskOutcome, TaskStatus, TaskSubmitError, DEFAULT_TASK_QUEUE,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

fn probe(wait: bool) -> Probe {
    Probe { wait, failures: 0 }
}

#[tokio::test]
async fn linked_cancel_survives_handle_drop_and_is_visible_after_reconnect() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let token = CancellationToken::new();
    let handle = host
        .service
        .submit(probe(false))
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    let id = handle.id();
    drop(handle);
    token.cancel();
    let follower = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    let remote = follower.service.lookup_task::<Probe>(id).await.unwrap();
    assert_eq!(
        tokio::time::timeout(STORAGE_SETTLE, settled(&remote))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
    assert_eq!(remote.status().await.unwrap(), TaskStatus::Cancelled);
    assert!(host.state.attempts.lock().unwrap().is_empty());
    follower.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn linked_cancel_reaches_a_handler_running_on_another_instance() {
    let fixture = DatabaseFixture::new().await;
    let mut config = settings();
    config.concurrency = 1;
    config.map_per_root_in_flight = 1;
    let submitter = Host::with_settings(Arc::new(fixture.store.clone()), 1, config).await;
    let root = submitter
        .service
        .submit(probe(true))
        .max_result(128)
        .await
        .unwrap();
    until(|| submitter.state.attempts.lock().unwrap().len() == 1).await;
    let executor = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    let token = CancellationToken::new();
    let queued = submitter
        .service
        .submit(probe(true))
        .max_result(128)
        .cancellation(token.clone())
        .await
        .unwrap();
    until(|| executor.state.attempts.lock().unwrap().len() == 1).await;
    token.cancel();
    assert_eq!(
        tokio::time::timeout(STORAGE_SETTLE, settled(&queued))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    until(|| executor.state.dropped.load(Ordering::Acquire) == 1).await;
    root.cancel().await.unwrap();
    executor.service.shutdown().await.unwrap();
    submitter.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn duplicate_admission_cannot_replace_the_first_cancellation_token() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let first = CancellationToken::new();
    let other = CancellationToken::new();
    let keyed = |token: &CancellationToken| {
        host.service
            .submit(probe(true))
            .max_result(128)
            .key("linked-canonical")
            .cancellation(token.clone())
    };
    let task = keyed(&first).await.unwrap();
    let duplicate = keyed(&other).await.unwrap();
    assert_eq!(task.id(), duplicate.id());
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    other.cancel();
    // 见证：`other` 之后触发的独立 token 已经落成 Cancelled，`other` 若被关联，它的取消此时也已生效。
    let witness_token = CancellationToken::new();
    let witness = host
        .service
        .submit(probe(false))
        .max_result(128)
        .cancellation(witness_token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    witness_token.cancel();
    assert_eq!(
        tokio::time::timeout(STORAGE_SETTLE, settled(&witness))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    assert_eq!(task.status().await.unwrap(), TaskStatus::Running);
    first.cancel();
    assert_eq!(
        tokio::time::timeout(STORAGE_SETTLE, settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn cancellation_watch_capacity_is_bounded_and_released_on_terminal_state() {
    let fixture = DatabaseFixture::new().await;
    let mut config = settings();
    config.result_items = 1;
    // 名额满时等到期限的 AdmissionTimeout 由内存集成用例 capacity_lifecycle 证明；这里的期限不在被测范围内。
    config.admission_timeout = UNTESTED_DEADLINE;
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, config).await;
    let first = CancellationToken::new();
    let task = host
        .service
        .submit(probe(false))
        .max_result(128)
        .cancellation(first.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    let waiting = CancellationToken::new();
    let admission = host
        .service
        .submit(probe(false))
        .max_result(128)
        .cancellation(waiting.clone())
        .after(Duration::from_secs(60));
    let cancel = async {
        tokio::task::yield_now().await;
        waiting.cancel();
    };
    let (result, ()) = tokio::join!(admission, cancel);
    assert_eq!(
        result.unwrap_err(),
        TaskSubmitError::CancelledBeforeAdmission
    );
    first.cancel();
    assert_eq!(
        tokio::time::timeout(STORAGE_SETTLE, settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    let next = host
        .service
        .submit(probe(false))
        .max_result(128)
        .cancellation(CancellationToken::new())
        .await
        .unwrap();
    assert!(matches!(
        tokio::time::timeout(STORAGE_SETTLE, settled(&next))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn stopping_the_submitter_does_not_cancel_its_durable_task() {
    let fixture = DatabaseFixture::new().await;
    // 提交方不领取 default 队列，任务在它停机时一定还在存储里等待，执行者只能是实例 2。
    let mut submitter = settings();
    submitter.queues = vec![QueueSettings::new(DEFAULT_TASK_QUEUE, 1).with_consume(false)];
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, submitter).await;
    let token = CancellationToken::new();
    let task = host
        .service
        .submit(probe(false))
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_millis(300))
        .await
        .unwrap();
    host.service.shutdown().await.unwrap();
    assert!(host.state.attempts.lock().unwrap().is_empty());
    token.cancel();
    let follower = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    assert_eq!(
        tokio::time::timeout(STORAGE_SETTLE, settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((2, 0))
    );
    follower.service.shutdown().await.unwrap();
}
