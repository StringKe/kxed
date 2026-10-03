use super::*;
use crate::health::{probe, PoolState, ProbeError};
use crate::plugin::abandon_start;
use crate::release::{bounded_release, release_sqlite, Released};
use kxed_core::plugin::{PluginError, PluginManager};
use kxed_core::{ConfigLoader, ConfigRepository};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement, TransactionTrait};
use std::fs;
use std::time::Duration;

async fn journal_mode(repository: ConfigRepository) -> String {
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();
    let row = connection
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA journal_mode",
        ))
        .await
        .unwrap()
        .expect("PRAGMA journal_mode returns one row");
    let mode = row.try_get::<String>("", "journal_mode").unwrap();
    manager.shutdown().await.unwrap();
    mode
}

/// 文件里的取值被 `.env` 覆盖：多进程共用文件库时运维可以只改环境变量切到 WAL。
#[tokio::test]
async fn the_configured_journal_mode_is_applied_with_environment_precedence() {
    let root = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}?mode=rwc", root.path().join("app.db").display());
    fs::create_dir_all(root.path().join("config")).unwrap();
    fs::write(
        root.path().join("config/database.toml"),
        format!("url = \"{url}\"\nsqlite_journal_mode = \"truncate\"\n"),
    )
    .unwrap();
    fs::write(
        root.path().join(".env"),
        "KXED__DATABASE__SQLITE_JOURNAL_MODE=wal\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);

    assert_eq!(journal_mode(loader().load().unwrap()).await, "truncate");
    assert_eq!(
        journal_mode(loader().read_dotenv(true).load().unwrap()).await,
        "wal"
    );
}

#[tokio::test]
async fn an_unset_journal_mode_keeps_the_sqlite_default() {
    let root = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}?mode=rwc", root.path().join("app.db").display());
    let repository = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(journal_mode(repository).await, "delete");
}

#[test]
fn unknown_modes_and_non_sqlite_urls_fail_closed_without_echoing_the_url() {
    for (url, mode) in [
        ("sqlite:secret.db?mode=rwc", "wall"),
        ("postgres://alice:secret@localhost/example", "wal"),
    ] {
        let repository = ConfigLoader::testing()
            .with_override("database.url", url)
            .unwrap()
            .with_override("database.sqlite_journal_mode", mode)
            .unwrap()
            .load()
            .unwrap();
        let error = repository
            .section::<DatabaseConfig>()
            .err()
            .expect("must fail closed")
            .to_string();
        assert!(error.contains("config section database"), "{error}");
        assert!(!error.contains("secret"), "{error}");
    }
}

/// SQLite 没有语句期限，值被接受但不生效；默认值不能让 SQLite 部署启动失败。
#[test]
fn statement_timeout_is_accepted_on_a_sqlite_url() {
    let defaults = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .load()
        .unwrap()
        .section::<DatabaseConfig>()
        .unwrap();
    assert_eq!(defaults.statement_timeout_ms, Some(30_000));
    assert_eq!(defaults.connect_options().get_statement_timeout(), None);
    let disabled = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.statement_timeout_ms", serde_json::Value::Null)
        .unwrap()
        .load()
        .unwrap()
        .section::<DatabaseConfig>()
        .unwrap();
    assert_eq!(disabled.statement_timeout_ms, None);
}

#[tokio::test]
async fn a_saturated_pool_keeps_readiness_while_the_database_answers() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap()
        .with_override("database.health_check_interval_secs", 1)
        .unwrap()
        .with_override("database.health_check_timeout_ms", 200)
        .unwrap()
        .with_override("database.health_failure_threshold", 1)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let readiness = manager.readiness();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();

    let transaction = connection.begin().await.unwrap();
    for _ in 0..50 {
        assert!(
            readiness.statuses().iter().all(|status| status.ready),
            "pool saturation must not degrade readiness"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    drop(transaction);
    manager.shutdown().await.unwrap();
}

/// reaper 每秒按 idle 与 lifetime 关闭池里唯一的连接，内存库的表与数据仍要留到 plugin 关闭。
#[tokio::test]
async fn a_memory_database_survives_pool_connection_recycling() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap()
        .with_override("database.idle_timeout_secs", 1)
        .unwrap()
        .with_override("database.max_lifetime_secs", 1)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();
    connection
        .execute_unprepared("CREATE TABLE notes (body TEXT NOT NULL)")
        .await
        .unwrap();
    connection
        .execute_unprepared("INSERT INTO notes (body) VALUES ('kept')")
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(3_500)).await;
    let row = connection
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT body FROM notes",
        ))
        .await
        .expect("the notes table must survive connection recycling")
        .expect("the inserted row must survive connection recycling");
    assert_eq!(row.try_get::<String>("", "body").unwrap(), "kept");
    manager.shutdown().await.unwrap();
}

/// 业务池占满只把探测转给复查池，复查池本身失败时仍按数据库故障上报。
#[tokio::test]
async fn a_failed_recheck_is_reported_while_the_pool_is_saturated() {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1);
    let connection = Database::connect(options).await.unwrap();
    let transaction = connection.begin().await.unwrap();
    let fallback = Database::connect("sqlite::memory:").await.unwrap();
    fallback.clone().close().await.unwrap();

    let result = probe(&connection, &fallback, Duration::from_millis(200), false).await;
    drop(transaction);
    assert!(matches!(result, Err(ProbeError::Failed(_))));
}

/// acquire 期限早于探测期限时，池占满以 `ConnectionAcquire(Timeout)` 返回，同样转给复查池。
#[tokio::test]
async fn an_acquire_timeout_on_a_saturated_pool_is_rechecked_not_failed() {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options
        .max_connections(1)
        .acquire_timeout(Duration::from_millis(100));
    let connection = Database::connect(options).await.unwrap();
    let transaction = connection.begin().await.unwrap();
    let fallback = Database::connect("sqlite::memory:").await.unwrap();

    let started = std::time::Instant::now();
    let result = probe(&connection, &fallback, Duration::from_secs(5), false).await;
    let elapsed = started.elapsed();
    drop(transaction);
    assert_eq!(
        result.ok(),
        Some(PoolState::Exhausted),
        "a saturated pool must be reported as exhausted, not as a database failure"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "acquire timeout must end the first ping: {elapsed:?}"
    );
}

/// 归还检查超过期限时返回错误，sqlx 据此硬关闭连接而不是放回池里。
#[tokio::test]
async fn a_release_check_past_its_limit_rejects_the_connection() {
    use sea_orm::sqlx::{Connection, SqliteConnection};
    let mut raw = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    assert_eq!(release_sqlite(&mut raw).await.unwrap(), Released::Clean);
    let hung = std::future::pending();
    let error = bounded_release(Duration::from_millis(50), hung)
        .await
        .unwrap_err();
    let timed_out = std::io::ErrorKind::TimedOut;
    assert!(
        matches!(&error, sea_orm::SqlxError::Io(io) if io.kind() == timed_out),
        "{error}"
    );
}

/// 配置出的池带归还 ping，健康连接归还后仍被复用，不会每次归还都关闭重建。
#[tokio::test]
async fn released_connections_return_to_the_configured_pool() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.section::<DatabaseConfig>().unwrap();
    let connection = Database::connect(config.connect_options()).await.unwrap();
    connection
        .execute_unprepared("CREATE TABLE kept (id INTEGER)")
        .await
        .unwrap();
    for _ in 0..3 {
        connection
            .execute_unprepared("INSERT INTO kept (id) VALUES (1)")
            .await
            .unwrap();
    }
    let count = Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) AS n FROM kept");
    let row = connection
        .query_one_raw(count)
        .await
        .unwrap()
        .expect("count returns one row");
    assert_eq!(row.try_get::<i64>("", "n").unwrap(), 3);
    connection.close().await.unwrap();
}

/// 启动回滚时关闭超时，返回的错误仍以原始启动错误为首因。
#[tokio::test]
async fn rollback_close_failure_keeps_the_start_error_as_primary() {
    let connection = Database::connect("sqlite::memory:").await.unwrap();
    let transaction = connection.begin().await.unwrap();
    let primary = PluginError::DuplicateState {
        state: "DatabaseConnection",
        first: "first",
        second: "second",
    };
    let error = abandon_start(&connection, Duration::from_millis(50), primary).await;
    drop(transaction);
    let PluginError::Rollback { primary, errors } = error else {
        panic!("close timeout must be reported as rollback: {error}");
    };
    assert!(matches!(*primary, PluginError::DuplicateState { .. }));
    assert_eq!(errors.len(), 1);
    assert!(errors[0].to_string().contains("database close timed out"));
}

/// 被取消语句的归还检查要等它剩余的结果，名额最迟在归还检查期限处让出；关池等到这时，比十分之一窗口更长也不报超时。
#[tokio::test]
async fn shutdown_waits_for_a_release_check_behind_a_cancelled_statement() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap()
        .with_override("database.release_ping_timeout_ms", 1_000)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_secs(3));
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();
    let slow = Statement::from_string(
        DbBackend::Sqlite,
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 50000000) SELECT COUNT(*) FROM n",
    );
    let cancelled =
        tokio::time::timeout(Duration::from_millis(100), connection.query_one_raw(slow)).await;
    assert!(
        cancelled.is_err(),
        "the slow statement must still be running"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    manager
        .shutdown()
        .await
        .expect("close waits for the release check instead of timing out after 300 ms");
}
