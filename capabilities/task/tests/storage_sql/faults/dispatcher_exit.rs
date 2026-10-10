use super::{until, DatabaseFixture, FaultStore, Host, Probe};
use crate::service_support::settings;
use kxed_task::storage::TaskStore;
use kxed_task::{CancellationToken, TaskStatus, TaskSubmitError};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// shutdown 等 dispatcher 超时而 abort 时，被丢弃的执行仍持有租约：交还要在 shutdown 返回前完成，调用方随后才能关闭存储。
#[tokio::test]
async fn an_aborted_dispatcher_releases_its_leases_before_shutdown_returns() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(30);
    // 每次交还受 control_deadline 约束：400ms 减去人为的 200ms 延迟，在并行负载下的真实库上会超时而留下租约。
    config.control_deadline = Some(config.storage_lease_duration / 3);
    let host = Host::with_settings(store.clone(), 1, config).await;
    let task = host
        .service
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| !host.state.attempts.lock().unwrap().is_empty()).await;
    store.slow_release_millis.store(200, Ordering::Release);
    assert!(host
        .service
        .shutdown_for(Duration::from_millis(50))
        .await
        .is_err());
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert!(!record.status.is_terminal(), "{:?}", record.status);
    assert!(record.lease.is_none(), "the release outlived shutdown");
}

/// dispatcher 因非暂时错误停止时，已触发的关联取消仍在控制时限内落库，新的关联提交答 `Closed`。
#[tokio::test]
async fn a_stopped_dispatcher_still_commits_a_linked_cancellation_already_raised() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.block_cancel.store(true, Ordering::Release);
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(3);
    config.control_deadline = Some(Duration::from_secs(1));
    let host = Host::with_settings(store.clone(), 1, config).await;
    let probe = || Probe {
        wait: false,
        failures: 0,
    };
    let token = CancellationToken::new();
    let handle = host
        .service
        .submit(probe())
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    token.cancel();
    until(|| store.cancel_calls.load(Ordering::Acquire) >= 1).await;
    store.corrupt_claim.store(true, Ordering::Release);
    let stopped = "kxed_task_storage_errors_total{operation=\"claim\"} 0\n";
    until(|| !host.service.render_metrics().contains(stopped)).await;
    let late = host
        .service
        .submit(probe())
        .max_result(128)
        .cancellation(CancellationToken::new())
        .after(Duration::from_secs(60))
        .await;
    assert_eq!(late.err(), Some(TaskSubmitError::Closed));
    store.block_cancel.store(false, Ordering::Release);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let record = fixture
                .store
                .inspect(handle.id())
                .await
                .unwrap()
                .found()
                .unwrap();
            if record.status == TaskStatus::Cancelled {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the raised cancellation is committed after the dispatcher stops");
    let _ = host.service.shutdown().await;
}

/// 清理的瞬时失败按存储重试间隔重排，不等无积压时的 60 秒清理间隔。
#[tokio::test]
async fn a_failed_prune_retries_after_the_storage_backoff() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.fail_prunes.store(3, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    until(|| store.fail_prunes.load(Ordering::Acquire) == 0).await;
    assert_eq!(host.service.shutdown().await, Ok(()));
}
