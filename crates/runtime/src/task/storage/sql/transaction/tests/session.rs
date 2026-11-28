use super::super::super::SqlTaskStore;
use super::{admission, database_url};
use crate::task::storage::TaskStore;
use crate::task::TaskStatus;
use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use sea_orm::sea_query::Query;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn database_releases_idle_transaction_locks_without_client_cleanup() {
    let mut options = ConnectOptions::new(database_url());
    options.max_connections(2).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let store = SqlTaskStore::new(
        database.clone(),
        uuid::Uuid::new_v4().to_string(),
        ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    let original = admission(b"original");
    let id = original.id;
    store.admit(original).await.unwrap();
    let transaction = store.begin_transaction().await.unwrap();
    let statement = Query::update()
        .table(super::super::super::TABLE)
        .value("input", b"uncommitted".to_vec())
        .cond_where(store.by_id(id))
        .to_owned();
    transaction.execute(&statement).await.unwrap();
    // 取消可能在锁后面等到服务器回收事务；保留期不在被测范围，取长值免得记录在读回前过期。
    let deadline = tokio::time::Instant::now() + kxed_core::testing::STORAGE_SETTLE;
    loop {
        let retention = kxed_core::testing::UNTESTED_LEASE;
        let cancel = store.cancel(id, Bytes::new(), retention, Actor::system());
        let cancelled = tokio::time::timeout_at(deadline, cancel)
            .await
            .expect("cancel stayed blocked behind the idle transaction lock");
        if matches!(cancelled, Ok(Some(TaskStatus::Cancelled))) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the server never reclaimed the idle transaction lock: {cancelled:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(
        store.get(id).await.unwrap().unwrap().admission.input,
        Bytes::from_static(b"original")
    );
    assert!(transaction.commit().await.is_err());
    let cleanup = Query::delete()
        .from_table(super::super::super::TABLE)
        .cond_where(store.by_id(id))
        .to_owned();
    database.execute(&cleanup).await.unwrap();
    database.close().await.unwrap();
}

/// 事务外的续租、释放与观察同样受会话级等待上限约束，迁移用过的唯一连接也不例外。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn statements_outside_transactions_carry_session_wait_limits() {
    let url = database_url();
    let (backend, query, expected): (_, _, &[&str]) = if url.starts_with("postgres") {
        (
            DbBackend::Postgres,
            "SELECT current_setting('statement_timeout') AS a, current_setting('lock_timeout') AS b",
            &["5s", "5s"],
        )
    } else {
        (
            DbBackend::MySql,
            "SELECT CAST(@@SESSION.lock_wait_timeout AS CHAR) AS a, CAST(@@SESSION.innodb_lock_wait_timeout AS CHAR) AS b",
            &["5", "5"],
        )
    };
    let config = super::super::super::SqlTaskStoreConfig {
        url: url.into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 1,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    assert_ne!(
        store.driver.dialect().audit,
        kxed_core::audit::SqlDialect::TiDb,
        "TiDB bounds waits with its own session variables; services rounds leaves this case out of the tidb round"
    );
    let row = store
        .database
        .query_one_raw(Statement::from_string(backend, query))
        .await
        .unwrap()
        .unwrap();
    let limits = [
        row.try_get::<String>("", "a").unwrap(),
        row.try_get::<String>("", "b").unwrap(),
    ];
    assert_eq!(limits.as_slice(), expected);
    store.close().await.unwrap();
}

/// 绕过 sqlx 的 BEGIN 与回复前被取消的 BEGIN 均不计入嵌套深度；回池探测必须结束未计数的事务（PostgreSQL 关闭连接，MySQL 与 TiDB 回滚），避免单连接池后续事务外写入落入未提交事务。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn postgres_released_connection_never_carries_an_uncounted_transaction() {
    let url = database_url();
    let postgres = url.starts_with("postgres");
    let config = super::super::super::SqlTaskStoreConfig {
        url: url.clone().into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 1,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let task = admission(b"original");
    let id = task.id;
    store.admit(task).await.unwrap();
    let connection = || async {
        let query = if postgres {
            "SELECT CAST(pg_backend_pid() AS BIGINT) AS id"
        } else {
            "SELECT CAST(CONNECTION_ID() AS SIGNED) AS id"
        };
        let query = Statement::from_string(store.database.get_database_backend(), query);
        let row = store.database.query_one_raw(query).await.unwrap().unwrap();
        row.try_get::<i64>("", "id").unwrap()
    };
    let clean = connection().await;
    assert_eq!(
        connection().await,
        clean,
        "a clean connection must return to the pool"
    );
    store.database.execute_unprepared("BEGIN").await.unwrap();
    if postgres {
        assert_ne!(connection().await, clean);
    }
    let write = Query::update()
        .table(super::super::super::TABLE)
        .value("input", b"carried".to_vec())
        .cond_where(store.by_id(id))
        .to_owned();
    store.database.execute(&write).await.unwrap();
    let observer = Database::connect(ConnectOptions::new(url)).await.unwrap();
    let read = Query::select()
        .column("input")
        .from(super::super::super::TABLE)
        .cond_where(store.by_id(id))
        .to_owned();
    let row = observer.query_one(&read).await.unwrap().unwrap();
    assert_eq!(
        row.try_get::<Vec<u8>>("", "input").unwrap(),
        b"carried".to_vec(),
        "a write after the released BEGIN must be committed, not held in an uncounted transaction"
    );
    observer.close().await.unwrap();
    store.close().await.unwrap();
}
