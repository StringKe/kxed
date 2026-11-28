use super::support::{admission, DatabaseFixture};
use kxed_core::audit::ActorIdKind;
use kxed_runtime::task::storage::{SqlTaskStore, TaskStore, TaskStoreError};
use sea_orm::{ConnectOptions, Database, TransactionTrait};
use std::time::Duration;

/// 应用传入的单连接池被一条事务占住时，接纳等不到连接：语句没有发出，返回 `Overloaded` 而不是 `Unavailable`，记录确定不存在。
#[tokio::test]
async fn admission_on_a_saturated_pool_is_overloaded_and_not_written() {
    let fixture = DatabaseFixture::new().await;
    let mut options = ConnectOptions::new(fixture.url.as_str());
    options
        .max_connections(1)
        .min_connections(1)
        .acquire_timeout(Duration::from_millis(300))
        .sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    let store = SqlTaskStore::new(database.clone(), &fixture.namespace, ActorIdKind::BigInt)
        .await
        .unwrap();
    let held = database.begin().await.unwrap();
    let queued = admission();
    assert_eq!(
        store.admit(queued.clone()).await,
        Err(TaskStoreError::Overloaded)
    );
    held.rollback().await.unwrap();
    assert!(store.get(queued.id).await.unwrap().is_none());
    let admitted = admission();
    assert_eq!(store.admit(admitted.clone()).await, Ok(admitted.id));
    database.close().await.unwrap();
}
