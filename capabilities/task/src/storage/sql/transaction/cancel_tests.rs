use super::super::{SqlTaskStore, SqlTaskStoreConfig, TABLE};
use super::tests::admission;
use crate::storage::{TaskStore, TaskStoreError};
use kxed_core::audit::Actor;
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::time::Duration;
use tokio::time::Instant;

/// 取消的 UPDATE 被外部行锁卡住时调用方放弃：续跑到期后的回滚不再另续一个 `connect_timeout`，
/// 许可在放弃后约一个 `connect_timeout` 交还，外部行锁此时仍未释放。
#[tokio::test]
async fn an_abandoned_cancel_returns_its_control_permit_within_one_connect_timeout() {
    let Ok(url) = std::env::var("KXED_TEST_TASK_DATABASE_URL") else {
        eprintln!("SKIP: requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL or MySQL");
        return;
    };
    if !url.starts_with("postgres") && !url.starts_with("mysql") {
        eprintln!("SKIP: SQLite does not bound the continuation of abandoned cancels");
        return;
    }
    let connect_timeout = Duration::from_secs(1);
    let config = SqlTaskStoreConfig {
        url: url.into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 2,
        connect_timeout,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let gate = store.control_gate.clone().unwrap();
    let blocked = admission(b"blocked-cancel");
    store.admit(blocked.clone()).await.unwrap();
    let lock = store.database.begin().await.unwrap();
    let statement = Query::update()
        .table(TABLE)
        .value("input", b"locked".to_vec())
        .cond_where(store.by_id(blocked.id))
        .to_owned();
    lock.execute(&statement).await.unwrap();
    let deadline = Instant::now() + Duration::from_millis(300);
    let cancelled = store.cancel_within(
        blocked.id,
        bytes::Bytes::new(),
        Duration::from_secs(60),
        Actor::system(),
        deadline,
    );
    assert_eq!(
        cancelled.await,
        Err(TaskStoreError::CommitUnknown(blocked.id))
    );
    assert_eq!(
        gate.shared.available_permits(),
        0,
        "the permit must stay with the cancel left running on its connection"
    );
    let bound = deadline + connect_timeout + Duration::from_millis(500);
    let returned = tokio::time::timeout_at(bound, async {
        while gate.shared.available_permits() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    assert!(
        returned.await.is_ok(),
        "an abandoned cancel must return its permit within one connect_timeout of being abandoned"
    );
    lock.rollback().await.unwrap();
    store.close().await.unwrap();
}
