use super::super::{SqlTaskStore, SqlTaskStoreConfig, TABLE};
use super::tests::admission;
use crate::storage::{TaskClaim, TaskStore};
use crate::TaskStatus;
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::time::Duration;
use tokio::time::Instant;

/// 终态提交的 UPDATE 被外部行锁卡住时调用方放弃：回滚与事务体共用续跑的截止时刻，不再另续一个 `connect_timeout`。
/// 回池探测同样卡在未回复的语句上，到期断开，所以连接在放弃后续跑与探测各一个 `connect_timeout` 内空出。
#[tokio::test]
async fn an_abandoned_finish_frees_its_connection_after_one_continuation_and_one_release_probe() {
    let Ok(url) = std::env::var("KXED_TEST_TASK_DATABASE_URL") else {
        eprintln!("SKIP: requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL or MySQL");
        return;
    };
    if !url.starts_with("postgres") && !url.starts_with("mysql") {
        eprintln!("SKIP: SQLite settles in group commit, not in a detached transaction");
        return;
    }
    // TLS 连接被回池探测断开时，sqlx 的 rustls 关闭要等服务端回包才放出名额（STORAGE.md 回池探测一节），这里用明文连接只看截止时刻。
    let separator = if url.contains('?') { '&' } else { '?' };
    let plaintext = if url.starts_with("postgres") {
        "sslmode=disable"
    } else {
        "ssl-mode=disabled"
    };
    let connect_timeout = Duration::from_secs(1);
    let config = SqlTaskStoreConfig {
        url: format!("{url}{separator}{plaintext}").into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 2,
        connect_timeout,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let blocked = admission(b"blocked-finish");
    store.admit(blocked.clone()).await.unwrap();
    let claim = TaskClaim {
        owner: [7; 16],
        declarations: vec![blocked.task_type.clone()],
        limit: 1,
        lease_for: Duration::from_secs(60),
    };
    let claimed = store.claim(claim).await.unwrap();
    let lease = claimed[0].lease.unwrap();
    let lock = store.database.begin().await.unwrap();
    let statement = Query::update()
        .table(TABLE)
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
