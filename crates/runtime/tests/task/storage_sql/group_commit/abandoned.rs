use super::{admission, grouped, leases, row_lock_fixture, spawn_checkpoint, spawn_finish, store};
use super::{RowLock, TaskStore};
use kxed_core::testing::EVENT_LIMIT;

// 单连接池让后续接纳同时见证批次通道与池连接归还，不能靠另一条空闲连接掩盖泄漏。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (MySQL)"]
async fn mysql_an_abandoned_started_admission_returns_its_batch_lane_and_connection() {
    let fixture = row_lock_fixture().await;
    assert!(
        grouped(&fixture).await,
        "this case requires Server group commit"
    );
    let store = store(&fixture, 1).await;
    let blocked = admission();
    store.admit(blocked.clone()).await.unwrap();
    let held = RowLock::hold(&fixture, blocked.id).await;
    let waiting = {
        let store = store.clone();
        super::enqueued(async move { store.admit(blocked).await })
    };
    held.until_waiters(1).await;
    waiting.abort();
    assert!(waiting.await.unwrap_err().is_cancelled());
    // 不释放外部锁：批次必须自行到期并交还资源，而不是依赖调用方继续 poll 或锁被放开。
    let next = tokio::time::timeout(EVENT_LIMIT, store.admit(admission()))
        .await
        .expect("an abandoned admission must not starve the next batch")
        .unwrap();
    assert!(store.get(next).await.unwrap().is_some());
    held.release().await;
    store.close().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (MySQL)"]
async fn mysql_an_abandoned_started_finish_returns_its_batch_lane_and_connection() {
    let fixture = row_lock_fixture().await;
    assert!(
        grouped(&fixture).await,
        "this case requires Server group commit"
    );
    let store = store(&fixture, 1).await;
    let lease = leases(&store, 1).await[0];
    let held = RowLock::hold(&fixture, lease.id).await;
    let waiting = spawn_finish(&store, lease);
    held.until_waiters(1).await;
    waiting.abort();
    assert!(waiting.await.unwrap_err().is_cancelled());
    let next = tokio::time::timeout(EVENT_LIMIT, store.admit(admission()))
        .await
        .expect("an abandoned finish must not starve the next batch")
        .unwrap();
    assert!(store.get(next).await.unwrap().is_some());
    held.release().await;
    store.close().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (MySQL)"]
async fn mysql_an_abandoned_queued_admission_is_skipped_without_starving_the_next_batch() {
    let fixture = row_lock_fixture().await;
    assert!(
        grouped(&fixture).await,
        "this case requires Server group commit"
    );
    let store = store(&fixture, 1).await;
    let lease = leases(&store, 1).await[0];
    let held = RowLock::hold(&fixture, lease.id).await;
    let stalled = spawn_checkpoint(&store, lease);
    held.until_waiters(1).await;
    let abandoned = admission();
    let id = abandoned.id;
    let waiting = {
        let store = store.clone();
        super::enqueued(async move { store.admit(abandoned).await })
    };
    waiting.abort();
    assert!(waiting.await.unwrap_err().is_cancelled());
    held.release().await;
    assert_eq!(stalled.await.unwrap(), Ok(true));
    let next = tokio::time::timeout(EVENT_LIMIT, store.admit(admission()))
        .await
        .expect("a cancelled queued admission must not starve the next batch")
        .unwrap();
    assert!(store.get(next).await.unwrap().is_some());
    assert!(store.get(id).await.unwrap().is_none());
    store.close().await.unwrap();
}
