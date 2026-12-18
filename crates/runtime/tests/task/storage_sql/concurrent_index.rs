use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStore, TaskStoreError};
use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
use std::time::Duration;

/// 每个用例在自己的库里删建格式索引：共用库上缺索引或有进行中的构建会让同时迁移的其他用例启动失败。
async fn postgres_url(name: &str) -> String {
    let shared = std::env::var("KXED_TEST_TASK_DATABASE_URL")
        .expect("KXED_TEST_TASK_DATABASE_URL must name the PostgreSQL test database");
    assert!(
        shared.starts_with("postgres"),
        "only PostgreSQL builds added indexes concurrently; services rounds runs these cases only in the pg round"
    );
    let database = format!("kxed_task_index_{name}");
    let admin = sea_orm::Database::connect(&shared).await.unwrap();
    // `WITH (FORCE)` 要 PostgreSQL 13，先踢掉连接再删库在 12 上同样成立。
    for statement in [
        format!(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{database}'"
        ),
        format!("DROP DATABASE IF EXISTS {database}"),
        format!("CREATE DATABASE {database}"),
    ] {
        admin.execute_unprepared(&statement).await.unwrap();
    }
    admin.close().await.unwrap();
    let mut url = url::Url::parse(&shared).unwrap();
    url.set_path(&database);
    url.into()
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
    scalar(database, "SELECT COUNT(*) AS value FROM pg_catalog.pg_class c JOIN pg_catalog.pg_index i ON i.indexrelid = c.oid WHERE pg_catalog.pg_table_is_visible(c.oid) AND c.relname = 'kxed_task_records_other_format' AND i.indisvalid AND i.indisready").await == 1
}

const FORMAT_INDEX: &str = "FROM pg_catalog.pg_class c WHERE pg_catalog.pg_table_is_visible(c.oid) AND c.relname = 'kxed_task_records_other_format'";

async fn wait_for_index_build(database: &sea_orm::DatabaseConnection) {
    let query = format!("SELECT COUNT(*) AS value {FORMAT_INDEX}");
    while scalar(database, &query).await == 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!format_index_valid(database).await);
}

async fn cut_off_build_completes(url: String, disconnect_window: Duration) {
    let config = SqlTaskStoreConfig::default()
        .with_url(url.clone())
        .with_namespace(format!("t{}", uuid::Uuid::new_v4().simple()));
    SqlTaskStore::connect(&config)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    database
        .execute_unprepared("DROP INDEX kxed_task_records_other_format")
        .await
        .unwrap();
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("LOCK TABLE kxed_task_records IN ROW EXCLUSIVE MODE")
        .await
        .unwrap();
    let truncated = config.clone().with_startup_timeout(EVENT_LIMIT);
    let connecting = SqlTaskStore::connect(&truncated);
    tokio::pin!(connecting);
    tokio::select! {
        _ = &mut connecting => panic!("startup ended before the concurrent index build began"),
        () = wait_for_index_build(&database) => {}
    }
    tokio::time::pause();
    tokio::time::advance(EVENT_LIMIT).await;
    tokio::time::resume();
    assert!(matches!(connecting.await, Err(TaskStoreError::Unavailable)));
    tokio::time::sleep(disconnect_window).await;
    assert!(!format_index_valid(&database).await);
    writer.rollback().await.unwrap();
    let completed = tokio::time::timeout(EVENT_LIMIT, async {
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
    cut_off_build_completes(postgres_url("cut_off").await, Duration::ZERO).await;
}

/// 连接默认开启客户端断开检查（服务器、库或角色级配置）时，被截断的补建同样建完。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL)"]
async fn a_cut_off_postgres_index_build_completes_even_when_connections_check_for_disconnects() {
    let url = postgres_url("checked").await;
    let interval = "SELECT COALESCE(MAX(setting::bigint), -1) AS value FROM pg_catalog.pg_settings WHERE name = 'client_connection_check_interval'";
    let database = sea_orm::Database::connect(&url).await.unwrap();
    let supported = scalar(&database, interval).await >= 0;
    database.close().await.unwrap();
    assert!(
        supported,
        "client_connection_check_interval requires PostgreSQL 14 or later"
    );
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
    let url = postgres_url("manual").await;
    let config = SqlTaskStoreConfig::default()
        .with_url(url.clone())
        .with_namespace(format!("t{}", uuid::Uuid::new_v4().simple()));
    SqlTaskStore::connect(&config)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    database
        .execute_unprepared("DROP INDEX kxed_task_records_other_format")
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
            .execute_unprepared("CREATE INDEX CONCURRENTLY kxed_task_records_other_format ON kxed_task_records (namespace) WHERE format_version <> 1")
            .await
            .map(drop);
        operator.close().await.unwrap();
        built
    });
    tokio::time::timeout(EVENT_LIMIT, wait_for_index_build(&database))
        .await
        .expect("the manual build never created its index");
    let oid = format!("SELECT c.oid::bigint AS value {FORMAT_INDEX}");
    let manual_index = scalar(&database, &oid).await;

    let truncated = config.clone().with_startup_timeout(Duration::from_secs(1));
    assert!(matches!(
        SqlTaskStore::connect(&truncated).await,
        Err(TaskStoreError::Unavailable)
    ));
    let queued_drop = "SELECT COUNT(*) AS value FROM pg_catalog.pg_stat_activity WHERE pid <> pg_catalog.pg_backend_pid() AND state = 'active' AND query LIKE 'DROP INDEX CONCURRENTLY%kxed_task_records_other_format%'";
    assert_eq!(scalar(&database, queued_drop).await, 0);
    writer.rollback().await.unwrap();
    manual.await.unwrap().unwrap();
    assert!(format_index_valid(&database).await);
    assert_eq!(scalar(&database, &oid).await, manual_index);
    let store = SqlTaskStore::connect(&config).await.unwrap();
    store.close().await.unwrap();
    database.close().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL)"]
async fn a_failed_concurrent_index_build_is_replaced_without_losing_tasks() {
    let url = postgres_url("invalid").await;
    let config = SqlTaskStoreConfig::default().with_url(url.clone());
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let first = store.admit(super::support::admission()).await.unwrap();
    let second = store.admit(super::support::admission()).await.unwrap();
    store.close().await.unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    database
        .execute_unprepared("DROP INDEX kxed_task_records_other_format")
        .await
        .unwrap();
    let failed = database.execute_unprepared(
        "CREATE UNIQUE INDEX CONCURRENTLY kxed_task_records_other_format ON kxed_task_records (namespace)"
    ).await;
    assert!(failed.is_err());
    assert_eq!(scalar(&database,
        "SELECT COUNT(*) AS value FROM pg_index WHERE indexrelid = 'kxed_task_records_other_format'::regclass AND NOT indisvalid"
    ).await, 1);
    let store = SqlTaskStore::connect(&config).await.unwrap();
    assert!(format_index_valid(&database).await);
    assert_eq!(scalar(&database,
        "SELECT COUNT(*) AS value FROM pg_index WHERE indexrelid = 'kxed_task_records_other_format'::regclass AND NOT indisunique AND indpred IS NOT NULL"
    ).await, 1);
    for id in [first, second] {
        assert!(store.get(id).await.unwrap().is_some());
    }
    store.close().await.unwrap();
    database.close().await.unwrap();
}
