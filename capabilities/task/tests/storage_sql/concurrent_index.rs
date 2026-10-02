use kxed_task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStoreError};
use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
use std::time::Duration;

/// 这些用例都删掉并重建共用表上的同一个格式索引，同一进程内逐个执行；nextest 下由 `task-sql-index` 组互斥。
static INDEX_DDL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn postgres_url() -> Option<String> {
    let Ok(url) = std::env::var("KXED_TEST_TASK_DATABASE_URL") else {
        eprintln!("SKIP: requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL");
        return None;
    };
    if !url.starts_with("postgres") {
        eprintln!("SKIP: only PostgreSQL builds added indexes concurrently");
        return None;
    }
    Some(url)
}

async fn scalar(database: &sea_orm::DatabaseConnection, query: &str) -> i64 {
    database
        .query_one_raw(Statement::from_string(DbBackend::Postgres, query))
        .await
        .unwrap()
        .unwrap()
        .try_get::<i64>("", "value")
        .unwrap()
}

async fn format_index_valid(database: &sea_orm::DatabaseConnection) -> bool {
    scalar(database, "SELECT COUNT(*) AS value FROM pg_catalog.pg_class c JOIN pg_catalog.pg_index i ON i.indexrelid = c.oid WHERE pg_catalog.pg_table_is_visible(c.oid) AND c.relname = 'kxed_task_other_format' AND i.indisvalid AND i.indisready").await == 1
}

async fn cut_off_build_completes(url: String) {
    let config = SqlTaskStoreConfig {
        url: url.clone().into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        ..Default::default()
    };
    SqlTaskStore::connect(&config)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    database
        .execute_unprepared("DROP INDEX IF EXISTS kxed_task_other_format")
        .await
        .unwrap();
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("LOCK TABLE kxed_task_records IN ROW EXCLUSIVE MODE")
        .await
        .unwrap();
    let truncated = SqlTaskStoreConfig {
        startup_timeout: Duration::from_secs(1),
        ..config.clone()
    };
    assert!(SqlTaskStore::connect(&truncated).await.is_err());
    assert!(!format_index_valid(&database).await);
    writer.rollback().await.unwrap();
    let completed = tokio::time::timeout(Duration::from_secs(10), async {
        while !format_index_valid(&database).await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    assert!(
        completed.await.is_ok(),
        "the abandoned concurrent build must finish on the server without another startup"
    );
    let store = SqlTaskStore::connect(&config).await.unwrap();
    assert!(format_index_valid(&database).await);
    store.close().await.unwrap();
    database.close().await.unwrap();
}

/// 补建被 `startup_timeout` 截断后，服务端仍把 `CONCURRENTLY` 建完：不等下一次启动重建，索引自己变为有效。
#[tokio::test]
async fn a_postgres_index_build_cut_off_by_the_startup_timeout_still_completes() {
    let Some(url) = postgres_url() else { return };
    let _ddl = INDEX_DDL.lock().await;
    cut_off_build_completes(url).await;
}

/// 连接默认开启客户端断开检查（服务器、库或角色级配置）时，被截断的补建同样建完。
#[tokio::test]
async fn a_cut_off_postgres_index_build_completes_even_when_connections_check_for_disconnects() {
    let Some(url) = postgres_url() else { return };
    let interval = "SELECT COALESCE(MAX(setting::bigint), -1) AS value FROM pg_catalog.pg_settings WHERE name = 'client_connection_check_interval'";
    let database = sea_orm::Database::connect(&url).await.unwrap();
    let supported = scalar(&database, interval).await >= 0;
    database.close().await.unwrap();
    if !supported {
        eprintln!("SKIP: client_connection_check_interval requires PostgreSQL 14");
        return;
    }
    let separator = if url.contains('?') { '&' } else { '?' };
    let checked = format!("{url}{separator}options%5Bclient_connection_check_interval%5D=100");
    let database = sea_orm::Database::connect(&checked).await.unwrap();
    assert_eq!(scalar(&database, interval).await, 100);
    database.close().await.unwrap();
    let _ddl = INDEX_DDL.lock().await;
    cut_off_build_completes(checked).await;
}

/// 手工预建的 `CONCURRENTLY` 进行中时启动：启动返回 `Unavailable`，不删除那个尚未生效的索引，手工构建照常建完。
#[tokio::test]
async fn a_startup_during_a_manual_postgres_index_build_leaves_that_build_alone() {
    let Some(url) = postgres_url() else { return };
    let _ddl = INDEX_DDL.lock().await;
    let config = SqlTaskStoreConfig {
        url: url.clone().into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        ..Default::default()
    };
    SqlTaskStore::connect(&config)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    database
        .execute_unprepared("DROP INDEX IF EXISTS kxed_task_other_format")
        .await
        .unwrap();
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("LOCK TABLE kxed_task_records IN ROW EXCLUSIVE MODE")
        .await
        .unwrap();
    let operator = sea_orm::Database::connect(&url).await.unwrap();
    let manual = tokio::spawn(async move {
        let built = operator
            .execute_unprepared("CREATE INDEX CONCURRENTLY IF NOT EXISTS kxed_task_other_format ON kxed_task_records (namespace) WHERE format_version <> 1")
            .await
            .map(drop);
        operator.close().await.unwrap();
        built
    });
    let index = "FROM pg_catalog.pg_class c WHERE pg_catalog.pg_table_is_visible(c.oid) AND c.relname = 'kxed_task_other_format'";
    let started = tokio::time::timeout(Duration::from_secs(10), async {
        while scalar(&database, &format!("SELECT COUNT(*) AS value {index}")).await == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    assert!(started.await.is_ok(), "the manual build never created its index");
    let oid = format!("SELECT c.oid::bigint AS value {index}");
    let manual_index = scalar(&database, &oid).await;
    assert!(!format_index_valid(&database).await);

    let truncated = SqlTaskStoreConfig {
        startup_timeout: Duration::from_secs(1),
        ..config.clone()
    };
    assert!(matches!(
        SqlTaskStore::connect(&truncated).await,
        Err(TaskStoreError::Unavailable)
    ));
    let queued_drop = "SELECT COUNT(*) AS value FROM pg_catalog.pg_stat_activity WHERE pid <> pg_catalog.pg_backend_pid() AND state = 'active' AND query LIKE 'DROP INDEX CONCURRENTLY%kxed_task_other_format%'";
    assert_eq!(scalar(&database, queued_drop).await, 0);
    writer.rollback().await.unwrap();
    manual.await.unwrap().unwrap();
    assert!(format_index_valid(&database).await);
    assert_eq!(scalar(&database, &oid).await, manual_index);
    let store = SqlTaskStore::connect(&config).await.unwrap();
    store.close().await.unwrap();
    database.close().await.unwrap();
}
