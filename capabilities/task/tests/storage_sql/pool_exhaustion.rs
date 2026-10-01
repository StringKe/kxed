use super::support::{admission, DatabaseFixture};
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_task::storage::{SqlTaskStore, TaskStore, TaskStoreError};
use sea_orm::{ConnectOptions, Database, TransactionTrait};
use std::time::Duration;

/// 唯一的池连接被占住时，接纳与取消在等连接阶段到期，语句没有发出：返回确定未写入的 `Overloaded`，不是 `CommitUnknown`。
#[tokio::test]
async fn admission_and_cancel_expiring_while_waiting_for_a_pool_connection_are_overloaded() {
    let Ok(url) = std::env::var("KXED_TEST_TASK_DATABASE_URL") else {
        return;
    };
    if url.starts_with("sqlite:") {
        return;
    }
    let fixture = DatabaseFixture::new().await;
    let mut options = ConnectOptions::new(url.as_str());
    options
        .max_connections(1)
        .min_connections(1)
        .sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    let store = SqlTaskStore::new(database.clone(), &fixture.namespace, ActorIdKind::BigInt)
        .await
        .unwrap();
    let admitted = store.admit(admission()).await.unwrap();
    let held = database.begin().await.unwrap();
    let deadline = || tokio::time::Instant::now() + Duration::from_millis(200);
    let queued = admission();
    let admit = store.admit_within(queued.clone(), deadline()).await;
    assert_eq!(admit, Err(TaskStoreError::Overloaded));
    let retention = Duration::from_secs(60);
    let result = "cancelled".into();
    let cancel = store.cancel_within(admitted, result, retention, Actor::system(), deadline());
    assert_eq!(cancel.await, Err(TaskStoreError::Overloaded));
    held.rollback().await.unwrap();
    assert!(store.get(queued.id).await.unwrap().is_none());
    let snapshot = store.inspect(admitted).await.unwrap().unwrap();
    assert!(!snapshot.status.is_terminal());
    database.close().await.unwrap();
}
