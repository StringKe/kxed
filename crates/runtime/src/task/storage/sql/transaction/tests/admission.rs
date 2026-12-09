use super::super::super::{SqlTaskStore, SqlTaskStoreConfig};
use super::{admission, database_url};
use crate::task::storage::{TaskStore, TaskStoreError};
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::time::Duration;

/// 逐项提交的接纳在 `BEGIN` 后、`COMMIT` 前超时放弃时，接纳许可随回滚保留至语句结束并在回滚完成后归还（MySQL 接纳经 group commit 通道数限流）。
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
        .table(store.records_table())
        .value("input", b"locked".to_vec())
        .cond_where(store.by_id(blocked.id))
        .to_owned();
    lock.execute(&statement).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
    let admitted = store.admit_by(blocked.clone(), deadline).await;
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
