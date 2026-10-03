//! `database.statement_timeout_ms` 经插件自己的 `connect_options` 落到真实服务端会话上。

use super::server_with;
use crate::DatabaseConfig;
use kxed_core::ConfigLoader;
use sea_orm::{Database, DatabaseConnection};
use std::sync::Arc;

fn config(url: &str, timeout_ms: Option<u64>) -> Arc<DatabaseConfig> {
    let mut loader = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap();
    if let Some(timeout_ms) = timeout_ms {
        loader = loader
            .with_override("database.statement_timeout_ms", timeout_ms)
            .unwrap();
    }
    loader.load().unwrap().section::<DatabaseConfig>().unwrap()
}

async fn connect(url: &str, timeout_ms: Option<u64>) -> DatabaseConnection {
    Database::connect(config(url, timeout_ms).connect_options())
        .await
        .unwrap()
}

#[cfg(feature = "postgres")]
#[tokio::test]
#[ignore = "requires KXED_SEAORM_TEST_DATABASE_URL pointing to an isolated PostgreSQL test database"]
async fn postgres_statements_are_cancelled_at_the_configured_timeout() {
    use sea_orm::{ConnectionTrait, Statement};
    let url = server_with("postgres");
    let defaults = connect(&url, None).await;
    let statement =
        Statement::from_string(defaults.get_database_backend(), "SHOW statement_timeout");
    let row = defaults.query_one_raw(statement).await.unwrap().unwrap();
    assert_eq!(row.try_get_by_index::<String>(0).unwrap(), "30s");
    defaults.close().await.unwrap();

    let short = connect(&url, Some(200)).await;
    let error = short
        .execute_unprepared("SELECT pg_sleep(2)")
        .await
        .expect_err("pg_sleep(2) must hit a 200ms statement_timeout");
    let cause = crate::ErrorCause::of(&error);
    assert!(cause.transient, "{cause:?}");
    assert_eq!(cause.code.as_deref(), Some("57014"), "{cause:?}");
    short.close().await.unwrap();
}

/// MySQL 与 TiDB 都跑：期限是建连时设置的会话变量，池内每条连接都带上它。
#[cfg(feature = "mysql")]
#[tokio::test]
#[ignore = "requires KXED_SEAORM_TEST_DATABASE_URL pointing to an isolated MySQL or TiDB test database"]
async fn mysql_sessions_carry_the_configured_max_execution_time() {
    use super::scalar;
    let url = server_with("mysql");
    let query = "SELECT CAST(@@SESSION.max_execution_time AS SIGNED)";
    let defaults = connect(&url, None).await;
    assert_eq!(scalar(&defaults, query).await, 30_000);
    defaults.close().await.unwrap();
    let short = connect(&url, Some(250)).await;
    assert_eq!(scalar(&short, query).await, 250);
    short.close().await.unwrap();
}
