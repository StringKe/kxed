use super::super::super::{SqlTaskStore, SqlTaskStoreConfig};
use super::{admission, database_url};
use crate::task::storage::{TaskClaim, TaskStore};
use crate::task::TaskStatus;
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::time::Duration;
use tokio::time::Instant;

/// 终态提交被外部行锁阻塞且调用方放弃时，回滚与事务体共享同一续跑截止时刻，连接在续跑与回池探测各一个 `connect_timeout` 内释放（MySQL 结算由 group commit 批次时限约束）。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or TiDB)"]
async fn an_abandoned_finish_frees_its_connection_after_one_continuation_and_one_release_probe() {
    let url = database_url();
    let connect_timeout = Duration::from_secs(1);
    let config = SqlTaskStoreConfig {
        url: url.into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 2,
        connect_timeout,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    assert!(
        store.driver.group().is_none(),
        "finishes on this backend run in group commit batches, not in an abandoned continuation"
    );
    let blocked = admission(b"blocked-finish");
    store.admit(blocked.clone()).await.unwrap();
    let claim = TaskClaim {
        owner: [7; 16],
        declarations: vec![blocked.task_type.clone()],
        limit: 1,
        lease_for: Duration::from_secs(60),
        limits: Vec::new(),
    };
    let claimed = store.claim(claim).await.unwrap();
    let lease = claimed[0].lease.unwrap();
    let lock = store.database.begin().await.unwrap();
    let statement = Query::update()
        .table(store.records_table())
        .value("input", b"locked".to_vec())
        .cond_where(store.by_id(blocked.id))
        .to_owned();
    lock.execute(&statement).await.unwrap();
    let deadline = Instant::now() + Duration::from_millis(300);
    let finished = store.finish(
        lease,
        TaskStatus::Succeeded,
        bytes::Bytes::new(),
        Duration::from_secs(60),
    );
    assert!(
        tokio::time::timeout_at(deadline, finished).await.is_err(),
        "the finish must still wait on the external row lock at the caller deadline"
    );
    let bound = deadline + 2 * connect_timeout + Duration::from_millis(500);
    let freed = tokio::time::timeout_at(bound, async {
        while store.database.execute_unprepared("SELECT 1").await.is_err() {}
    });
    assert!(
        freed.await.is_ok(),
        "the rollback of an abandoned finish must not add its own connect_timeout to the continuation"
    );
    lock.rollback().await.unwrap();
    store.close().await.unwrap();
}
