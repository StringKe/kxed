use super::super::super::{SqlTaskStore, SqlTaskStoreConfig, TABLE};
use super::{admission, database_url};
use crate::storage::{TaskStore, TaskStoreError};
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::time::Duration;

/// 接纳在 BEGIN 后、COMMIT 前到期被放弃，许可随回滚留到语句结束，回滚后交还，可用许可回到 `max_connections - 1`。
/// 逐项提交的接纳才走这道许可；MySQL 的接纳在 group commit 里由批次通道数约束连接。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or TiDB)"]
async fn an_admission_abandoned_inside_its_transaction_returns_the_admission_permit() {
    let url = database_url();
    let config = SqlTaskStoreConfig {
        url: url.into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 2,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    assert!(
        store.driver.group().is_none(),
        "admissions on this backend go through group commit, not the admission permit"
    );
    let gate = store.admission_gate.clone().unwrap();
    let blocked = admission(b"blocked");
    store.admit(blocked.clone()).await.unwrap();
    let lock = store.database.begin().await.unwrap();
    let statement = Query::update()
        .table(TABLE)
        .value("input", b"locked".to_vec())
        .cond_where(store.by_id(blocked.id))
        .to_owned();
    lock.execute(&statement).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
    let admitted = store.admit_within(blocked.clone(), deadline).await;
    assert_eq!(admitted, Err(TaskStoreError::CommitUnknown(blocked.id)));
    assert_eq!(
        gate.available_permits(),
        0,
        "the permit must stay with the statement the abandoned admission left running"
    );
    lock.rollback().await.unwrap();
    let returned = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while gate.available_permits() != config.max_connections as usize - 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    assert!(
        returned.await.is_ok(),
        "the abandoned admission must return its permit once its rollback ends"
    );
    store.close().await.unwrap();
}
