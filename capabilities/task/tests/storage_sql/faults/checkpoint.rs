use super::super::service_support::{
    options, settings, settled, until, Host, Probe, STORAGE_SETTLE,
};
use super::super::support::{retry_checkpoint, retrying, DatabaseFixture};
use super::FaultStore;
use kxed_task::storage::TaskStore;
use kxed_task::{InstanceTrigger, TaskId, TaskOutcome, TaskSettings, TaskStatus};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

fn probe() -> Probe {
    Probe {
        wait: false,
        failures: 0,
    }
}

/// 领取次数用例要求单次存储往返留在 control_deadline 内；负载下真实库往返超过 400ms 时按合同交还重领，计数会多一次。
fn loaded_settings() -> TaskSettings {
    let mut settings = settings();
    settings.storage_lease_duration = Duration::from_millis(4500);
    settings.control_deadline = Some(Duration::from_millis(1500));
    settings
}

#[tokio::test]
async fn transient_begin_failures_are_retried_inside_the_lease_without_a_reclaim() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.fail_checkpoints.store(3, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, loaded_settings()).await;
    let task = host
        .service
        .submit(probe(), InstanceTrigger::Now, options())
        .await
        .unwrap();
    let outcome = tokio::time::timeout(STORAGE_SETTLE, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(store.fail_checkpoints.load(Ordering::Acquire), 0);
    assert_eq!(store.claimed.load(Ordering::Acquire), 1);
    assert_eq!(host.state.attempts.lock().unwrap().len(), 1);
    host.service.shutdown().await.unwrap();
}

/// begin 已提交但确认一直丢失到本机放弃：handler 没有运行，交还前写回未开始，下一次领取仍是 attempt 0 而不是接管。
#[tokio::test]
async fn a_committed_begin_whose_reply_is_lost_does_not_count_as_a_takeover() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store
        .lose_first_begin_replies
        .store(true, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, loaded_settings()).await;
    let task = host
        .service
        .submit(probe(), InstanceTrigger::Now, options())
        .await
        .unwrap();
    let outcome = tokio::time::timeout(STORAGE_SETTLE, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert!(store.first_begin_lease.lock().unwrap().is_some());
    assert_eq!(store.claimed.load(Ordering::Acquire), 2);
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0]);
    host.service.shutdown().await.unwrap();
}

/// 停机丢弃了已提交、仍在等答复的 begin：handler 没有运行，交还前写回未开始，下一个 owner 仍以 attempt 0 运行。
#[tokio::test]
async fn shutdown_during_a_committed_begin_does_not_count_as_a_takeover() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    *store.hold_reply.lock().unwrap() = Some(TaskStatus::Running);
    let host = Host::new(store.clone(), 1).await;
    let task = host
        .service
        .submit(probe(), InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| store.first_begin_lease.lock().unwrap().is_some()).await;
    host.service
        .shutdown_for(Duration::from_secs(3))
        .await
        .unwrap();
    assert!(host.state.attempts.lock().unwrap().is_empty());
    let next = Host::new(Arc::new(fixture.store.clone()), 2).await;
    assert_eq!(terminal(&fixture, task.id()).await, TaskStatus::Succeeded);
    assert_eq!(*next.state.attempts.lock().unwrap(), vec![0]);
    next.service.shutdown().await.unwrap();
}

/// 停机撞上已提交、仍在等答复的 retry 检查点：交还前写回这次 retry，下一个 owner 从 attempt 1 开始，不重跑已失败的 attempt 0。
#[tokio::test]
async fn shutdown_during_an_unconfirmed_retry_keeps_the_next_attempt() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    *store.hold_reply.lock().unwrap() = Some(TaskStatus::Scheduled);
    let host = Host::new(store.clone(), 1).await;
    let failing = Probe {
        wait: false,
        failures: 1,
    };
    let retry = retrying("unconfirmed-retry", Duration::from_millis(200));
    let task = host
        .service
        .submit(failing, InstanceTrigger::Now, retry)
        .await
        .unwrap();
    retry_checkpoint(&fixture.store, task.id()).await;
    host.service
        .shutdown_for(Duration::from_secs(3))
        .await
        .unwrap();
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0]);
    let next = Host::new(Arc::new(fixture.store.clone()), 2).await;
    assert_eq!(terminal(&fixture, task.id()).await, TaskStatus::Succeeded);
    assert_eq!(*next.state.attempts.lock().unwrap(), vec![1]);
    next.service.shutdown().await.unwrap();
}

/// 停机打断正在运行的 attempt：写回未开始并回到 Queued，不显示成等待到期的 Scheduled。
#[tokio::test]
async fn an_attempt_interrupted_by_shutdown_returns_to_queued() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let running = Probe {
        wait: true,
        failures: 0,
    };
    let task = host
        .service
        .submit(running, InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| !host.state.attempts.lock().unwrap().is_empty()).await;
    host.service
        .shutdown_for(Duration::from_secs(3))
        .await
        .unwrap();
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(record.status, TaskStatus::Queued);
    assert!(record.lease.is_none());
}

async fn terminal(fixture: &DatabaseFixture, id: TaskId) -> TaskStatus {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let record = fixture.store.inspect(id).await.unwrap().found().unwrap();
            if record.status.is_terminal() {
                return record.status;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

/// begin 在整段租期内只得到瞬时失败时，本机不以「领取 -> 失败 -> 释放」的节奏反复重领同一条记录。
#[tokio::test]
async fn a_begin_that_stays_unavailable_does_not_reclaim_in_a_hot_loop() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.fail_checkpoints.store(usize::MAX, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, loaded_settings()).await;
    let task = host
        .service
        .submit(probe(), InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| store.claimed.load(Ordering::Acquire) >= 1).await;
    // 租期 4500ms，存储退避 20ms：修复前每次 begin 失败都立即释放并重领。
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(store.claimed.load(Ordering::Acquire), 1);
    assert!(host.state.attempts.lock().unwrap().is_empty());
    store.fail_checkpoints.store(0, Ordering::Release);
    let outcome = tokio::time::timeout(STORAGE_SETTLE, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(host.state.attempts.lock().unwrap().len(), 1);
    host.service.shutdown().await.unwrap();
}
