use kxed_task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStoreError};
use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
use std::time::Duration;

/// 每个用例在自己的库里删建格式索引：共用库上缺索引或有进行中的构建会让同时迁移的其他用例启动失败。
async fn postgres_url(name: &str) -> Option<String> {
    let shared = std::env::var("KXED_TEST_TASK_DATABASE_URL")
        .expect("KXED_TEST_TASK_DATABASE_URL must name the PostgreSQL test database");
    assert!(
        !shared.starts_with("sqlite:"),
        "concurrent index cases need a server database"
    );
    if !shared.starts_with("postgres") {
        eprintln!("SKIP: only PostgreSQL builds added indexes concurrently");
        return None;
    }
    let database = format!("kxed_task_index_{name}");
    let admin = sea_orm::Database::connect(&shared).await.unwrap();
    for statement in [
        format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)"),
        format!("CREATE DATABASE {database}"),
    ] {
        admin.execute_unprepared(&statement).await.unwrap();
    }
    admin.close().await.unwrap();
    let mut url = url::Url::parse(&shared).unwrap();
    url.set_path(&database);
    Some(url.into())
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

async fn cut_off_build_completes(url: String, disconnect_window: Duration) {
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
    tokio::time::sleep(disconnect_window).await;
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
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL)"]
async fn a_postgres_index_build_cut_off_by_the_startup_timeout_still_completes() {
    let Some(url) = postgres_url("cut_off").await else {
        return;
    };
    cut_off_build_completes(url, Duration::ZERO).await;
}

/// 连接默认开启客户端断开检查（服务器、库或角色级配置）时，被截断的补建同样建完。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL)"]
async fn a_cut_off_postgres_index_build_completes_even_when_connections_check_for_disconnects() {
    let Some(url) = postgres_url("checked").await else {
        return;
    };
    let interval = "SELECT COALESCE(MAX(setting::bigint), -1) AS value FROM pg_catalog.pg_settings WHERE name = 'client_connection_check_interval'";
    let database = sea_orm::Database::connect(&url).await.unwrap();
    let supported = scalar(&database, interval).await >= 0;
    database.close().await.unwrap();
    if !supported {
        eprintln!("SKIP: client_connection_check_interval requires PostgreSQL 14");
        return;
    }
    let database = sea_orm::Database::connect(&url).await.unwrap();
    database
        .execute_unprepared(
            "ALTER DATABASE kxed_task_index_checked SET client_connection_check_interval = 10",
        )
        .await
        .unwrap();
    database.close().await.unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    assert_eq!(scalar(&database, interval).await, 10);
    database.close().await.unwrap();
    // 服务端每 10ms 检查一次连接，放锁前留 20 个周期：检查生效时被截断的构建在这段时间里被中止。
    cut_off_build_completes(url, Duration::from_millis(200)).await;
}

/// 手工预建的 `CONCURRENTLY` 进行中时启动：启动返回 `Unavailable`，不删除那个尚未生效的索引，手工构建照常建完。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL)"]
async fn a_startup_during_a_manual_postgres_index_build_leaves_that_build_alone() {
    let Some(url) = postgres_url("manual").await else {
        return;
    };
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
    assert!(
        started.await.is_ok(),
        "the manual build never created its index"
    );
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
