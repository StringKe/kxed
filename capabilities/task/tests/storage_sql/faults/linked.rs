use super::{until, DatabaseFixture, FaultStore, Host, Probe};
use crate::service_support::{settings, settled, EVENT_LIMIT};
use crate::support::wake_driven;
use kxed_task::storage::{TaskStore, TaskStoreError};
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
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)) = error else {
        panic!("{error}");
    };
    token.cancel();
    let handle = host.service.lookup_task::<Probe>(id).await.unwrap();
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&handle))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    assert!(host.state.attempts.lock().unwrap().is_empty());
    host.service.shutdown().await.unwrap();
}

/// 确认未知而写入从未到达数据库时，监听不能无限持有结果槽位并持续查询。
#[tokio::test]
async fn an_unknown_admission_that_never_committed_releases_its_watch_after_a_lease() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.drop_admission.store(true, Ordering::Release);
    let mut config = settings();
    config.result_items = 1;
    let host = Host::with_settings(store.clone(), 1, config).await;
    let token = CancellationToken::new();
    let submit = |token: CancellationToken| {
        host.service
            .submit(Probe {
                wait: false,
                failures: 0,
            })
            .max_result(128)
            .cancellation(token)
            .after(Duration::from_secs(60))
    };
    let error = submit(token.clone()).await.unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)) = error else {
        panic!("{error}");
    };
    token.cancel();
    assert_eq!(
        submit(CancellationToken::new()).await.unwrap_err(),
        TaskSubmitError::AdmissionTimeout
    );
    // 监听在一个租期后退出，退出的唯一公开结果是归还唯一的结果槽位：拿到槽位的新提交同样丢掉写入，
    // 它的监听按 poll interval 短轮询；它轮询了几轮，已退出的监听不能再多查一次。
    store.drop_admission.store(true, Ordering::Release);
    let witness = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            match submit(CancellationToken::new()).await {
                Err(TaskSubmitError::Storage(TaskStoreError::CommitUnknown(witness))) => {
                    return witness
                }
                Err(TaskSubmitError::AdmissionTimeout) => {}
                Err(error) => panic!("{error}"),
                Ok(_) => panic!("the witness admission was meant to be dropped"),
            }
        }
    })
    .await
    .expect("the unknown admission never released its result slot");
    let inspections = |id| store.inspections.lock().unwrap().get(&id).copied();
    let inspected = inspections(id);
    until(|| inspections(witness).unwrap_or(0) >= 4).await;
    assert_eq!(inspections(id), inspected);
    host.service.shutdown().await.unwrap();
}

/// 已确认的关联监听不按 poll interval 逐条查询记录，token 触发仍立即提交取消。
#[tokio::test]
async fn a_confirmed_linked_watch_does_not_poll_its_record() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    let token = CancellationToken::new();
    let handle = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    let inspections = |id: kxed_task::TaskId| {
        store
            .inspections
            .lock()
            .unwrap()
            .get(&id)
            .copied()
            .unwrap_or(0)
    };
    until(|| inspections(handle.id()) >= 1).await;
    // 见证：写入从未落库的关联监听确认不了记录，按 poll interval 短轮询；它又轮询了几轮，已确认的监听仍不能多查一次。
    store.drop_admission.store(true, Ordering::Release);
    let error = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .cancellation(CancellationToken::new())
        .after(Duration::from_secs(60))
        .await
        .unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(witness)) = error else {
        panic!("{error}");
    };
    until(|| inspections(witness) >= 2).await;
    let before = inspections(handle.id());
    let polled = inspections(witness);
    until(|| inspections(witness) >= polled + 4).await;
    assert_eq!(inspections(handle.id()), before);
    token.cancel();
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&handle))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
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
            .submit(Probe {
                wait: false,
                failures: 0,
            })
            .max_result(128)
            .cancellation(pending_token)
            .after(Duration::from_secs(60))
            .await
    });
    until(|| store.admitted.lock().unwrap().is_some()).await;
    let id = store.admitted.lock().unwrap().unwrap();
    submit.abort();
    assert!(submit.await.unwrap_err().is_cancelled());
    token.cancel();
    let handle = host.service.lookup_task::<Probe>(id).await.unwrap();
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&handle))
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
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    token.cancel();
    until(|| store.cancel_calls.load(Ordering::Acquire) >= 2).await;
    store.lose_cancel_reply.store(true, Ordering::Release);
    store.block_cancel.store(false, Ordering::Release);
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&handle))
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
        .find_map(|line| line.strip_prefix("kxed_task_storage_error_total{operation=\"cancel\"} "))
        .unwrap()
        .parse()
        .unwrap();
    assert!(errors >= 3);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_transient_cancellation_failure_retries_before_the_next_idle_poll() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.block_cancel.store(true, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, wake_driven(settings())).await;
    let token = CancellationToken::new();
    let handle = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    token.cancel();
    until(|| store.cancel_calls.load(Ordering::Acquire) >= 1).await;
    store.block_cancel.store(false, Ordering::Release);
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&handle))
            .await
            .expect("取消写入暂时失败后必须短退避重试，不能等待 idle poll")
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    assert!(store.cancel_calls.load(Ordering::Acquire) >= 2);
    host.service.shutdown().await.unwrap();
}

/// 停机前已触发的关联取消在控制时限内落库，不随监听一起被丢弃。
#[tokio::test]
async fn a_linked_cancellation_raised_before_shutdown_is_committed() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.block_cancel.store(true, Ordering::Release);
    let mut config = settings();
    config.storage_poll_interval = Some(Duration::from_millis(300));
    config.storage_lease_duration = Duration::from_secs(3);
    config.control_timeout = Some(Duration::from_secs(1));
    let host = Host::with_settings(store.clone(), 1, config).await;
    let token = CancellationToken::new();
    let handle = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    token.cancel();
    until(|| store.cancel_calls.load(Ordering::Acquire) >= 1).await;
    store.block_cancel.store(false, Ordering::Release);
    let _ = host.service.shutdown_for(Duration::from_secs(3)).await;
    let record = fixture
        .store
        .inspect(handle.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(record.status, kxed_task::TaskStatus::Cancelled);
}

/// 单条关联记录的非暂时错误只结束它的监听，本机继续接纳、领取和结算其他任务。
#[tokio::test]
async fn a_corrupt_linked_record_stops_only_its_own_watch() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.corrupt_cancel.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let probe = || Probe {
        wait: false,
        failures: 0,
    };
    let token = CancellationToken::new();
    host.service
        .submit(probe())
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    token.cancel();
    until(|| store.cancel_calls.load(Ordering::Acquire) >= 1).await;
    until(|| {
        host.service
            .render_metrics()
            .contains("kxed_task_storage_error_total{operation=\"record\"} 1\n")
    })
    .await;
    let other = host.service.submit(probe()).max_result(128).await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&other))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)));
    assert_eq!(store.cancel_calls.load(Ordering::Acquire), 1);
    host.service.shutdown().await.unwrap();
}
