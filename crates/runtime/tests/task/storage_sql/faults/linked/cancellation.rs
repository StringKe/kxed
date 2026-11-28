use super::super::{until, DatabaseFixture, FaultStore, Host, Probe};
use crate::service_support::{settings, settled, EVENT_LIMIT};
use crate::support::wake_driven;
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{CancellationToken, TaskOutcome};
use std::sync::atomic::Ordering;
use std::time::Duration;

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

/// 停机前已触发的关联取消在控制超时内落库，不随监听一起丢弃。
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
    assert_eq!(record.status, kxed_runtime::task::TaskStatus::Cancelled);
}

/// 单条关联记录的非暂时错误只结束该记录的监听，本机继续接纳、领取和结算其他任务。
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
