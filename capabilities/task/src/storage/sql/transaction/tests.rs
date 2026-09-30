use super::super::SqlTaskStore;
use crate::storage::{StoredTaskType, TaskAdmission, TaskStore};
use crate::{TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use sea_orm::sea_query::Query;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};
use std::time::Duration;

#[tokio::test]
async fn database_releases_idle_transaction_locks_without_client_cleanup() {
    let Ok(url) = std::env::var("KXED_TEST_TASK_DATABASE_URL") else {
        eprintln!("SKIP: requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL or MySQL");
        return;
    };
    let mut options = ConnectOptions::new(url);
    options.max_connections(2).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    if database.get_database_backend() == DbBackend::Sqlite {
        eprintln!("SKIP: SQLite cannot terminate a suspended process holding a file lock");
        return;
    }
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
    let id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    store
        .admit(TaskAdmission {
            id,
            task_type: StoredTaskType {
                kind: 100,
                identity: "idle_transaction_test".into(),
                version: 1,
            },
            input: Bytes::from_static(b"original"),
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
            fingerprint: *blake3::hash(b"original").as_bytes(),
            actor: Actor::system(),
        })
        .await
        .unwrap();
    let transaction = store.begin_transaction().await.unwrap();
    let statement = Query::update()
        .table(super::super::TABLE)
        .value("input", b"uncommitted".to_vec())
        .cond_where(store.by_id(id))
        .to_owned();
    transaction.execute(&statement).await.unwrap();
    tokio::time::sleep(Duration::from_millis(5_500)).await;
    assert_eq!(
        tokio::time::timeout(
            Duration::from_secs(2),
            store.cancel(id, Bytes::new(), Duration::from_secs(1), Actor::system())
        )
        .await
        .unwrap()
        .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    assert_eq!(
        store.get(id).await.unwrap().unwrap().admission.input,
        Bytes::from_static(b"original")
    );
    assert!(transaction.commit().await.is_err());
    let cleanup = Query::delete()
        .from_table(super::super::TABLE)
        .cond_where(store.by_id(id))
        .to_owned();
    database.execute(&cleanup).await.unwrap();
    database.close().await.unwrap();
}

/// 事务外的续租、释放与观察同样受会话级等待上限约束，迁移用过的唯一连接也不例外。
#[tokio::test]
async fn statements_outside_transactions_carry_session_wait_limits() {
    let Ok(url) = std::env::var("KXED_TEST_TASK_DATABASE_URL") else {
        eprintln!("SKIP: requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL or MySQL");
        return;
    };
    let (backend, query, expected): (_, _, &[&str]) = if url.starts_with("postgres") {
        (
            DbBackend::Postgres,
            "SELECT current_setting('statement_timeout') AS a, current_setting('lock_timeout') AS b",
            &["5s", "5s"],
        )
    } else if url.starts_with("mysql") {
        (
            DbBackend::MySql,
            "SELECT CAST(@@SESSION.lock_wait_timeout AS CHAR) AS a, CAST(@@SESSION.innodb_lock_wait_timeout AS CHAR) AS b",
            &["5", "5"],
        )
    } else {
        eprintln!("SKIP: only PostgreSQL and MySQL have session wait limits");
        return;
    };
    let config = super::super::SqlTaskStoreConfig {
        url: url.into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 1,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    if store.driver.dialect().audit == kxed_core::audit::SqlDialect::TiDb {
        eprintln!("SKIP: TiDB bounds waits with its own session variables");
        store.close().await.unwrap();
        return;
    }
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

#[tokio::test]
async fn released_connection_never_carries_an_uncounted_transaction() {
    let Ok(url) = std::env::var("KXED_TEST_TASK_DATABASE_URL") else {
        eprintln!("SKIP: requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL");
        return;
    };
    if !url.starts_with("postgres") {
        eprintln!("SKIP: only PostgreSQL separates transaction start from statement start");
        return;
    }
    let config = super::super::SqlTaskStoreConfig {
        url: url.into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 1,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let backend = || async {
        let pid = Statement::from_string(DbBackend::Postgres, "SELECT pg_backend_pid() AS pid");
        let row = store.database.query_one_raw(pid).await.unwrap().unwrap();
        row.try_get::<i32>("", "pid").unwrap()
    };
    let clean = backend().await;
    assert_eq!(
        backend().await,
        clean,
        "a clean connection must return to the pool"
    );
    // 绕过 sqlx 的 BEGIN 与回复前被取消的 BEGIN 一样不计深度，唯一的连接回池时必须被关闭。
    store.database.execute_unprepared("BEGIN").await.unwrap();
    assert_ne!(backend().await, clean);
    store.close().await.unwrap();
}
