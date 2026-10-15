#![cfg(feature = "sqlite")]

use super::super::*;
use crate::health::{probe, PoolState, ProbeError};
use crate::plugin::abandon_start;
use crate::release::{bounded_release, release_sqlite, Released};
use kxed_core::plugin::{PluginError, PluginManager};
use kxed_core::ConfigLoader;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement, TransactionTrait};
use std::time::Duration;

/// SQLite 没有语句期限，值被接受但不生效；默认值不能让 SQLite 部署启动失败。
#[test]
fn statement_timeout_is_accepted_on_a_sqlite_url() {
    let defaults = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .unwrap();
    assert_eq!(defaults.statement_timeout, Some(Duration::from_secs(30)));
    assert_eq!(defaults.connect_options().get_statement_timeout(), None);
    let disabled = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.statement_timeout", serde_json::Value::Null)
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .unwrap();
    assert_eq!(disabled.statement_timeout, None);
}

#[tokio::test]
async fn a_saturated_pool_keeps_readiness_while_the_database_answers() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap()
        .with_override("database.health_check_interval", "1s")
        .unwrap()
        .with_override("database.health_check_timeout", "200ms")
        .unwrap()
        .with_override("database.health_check_failure_threshold", 1)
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
        .with_override("database.idle_timeout", "1s")
        .unwrap()
        .with_override("database.max_lifetime", "1s")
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
    let acquire = Duration::from_millis(100);
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).acquire_timeout(acquire);
    let connection = Database::connect(options).await.unwrap();
    let transaction = connection.begin().await.unwrap();
    let fallback = Database::connect("sqlite::memory:").await.unwrap();

    let limit = kxed_core::testing::UNTESTED_DEADLINE;
    let started = std::time::Instant::now();
    let result = probe(&connection, &fallback, limit, false).await;
    let elapsed = started.elapsed();
    drop(transaction);
    assert_eq!(
        result.ok(),
        Some(PoolState::Exhausted),
        "a saturated pool must be reported as exhausted, not as a database failure"
    );
    assert!(
        elapsed < kxed_core::testing::geometric_midpoint(acquire, limit),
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
    let config = repository.config::<DatabaseConfig>().unwrap();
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

/// `from_connection` 交进来的池连着另一个 SQLite 文件时，探测与内存库判定会落在错误的库上，启动以配置错误失败且不回显路径；同一个文件照常启动。
#[tokio::test]
async fn a_supplied_pool_on_another_database_fails_ready() {
    let directory = tempfile::tempdir().unwrap();
    let url = |name: &str| {
        let file = directory.path().join(name);
        format!("sqlite://{}?mode=rwc", file.display())
    };
    let boot = |supplied: DatabaseConnection| {
        let repository = ConfigLoader::testing()
            .with_override("database.url", url("configured.sqlite").as_str())
            .unwrap()
            .load()
            .unwrap();
        async move {
            let mut manager = PluginManager::new();
            manager.provide_framework_state(repository).unwrap();
            manager
                .register(SeaOrmPlugin::from_connection(supplied))
                .unwrap();
            let booted = manager.boot().await;
            (manager, booted)
        }
    };

    let other = Database::connect(url("other.sqlite")).await.unwrap();
    let (_, booted) = boot(other.clone()).await;
    let error = booted.expect_err("a pool on another database must not reach ready");
    let shown = error.to_string();
    assert!(error.is_configuration(), "{shown}");
    assert!(shown.contains(crate::identity::MISMATCH), "{shown}");
    let path = directory.path().to_str().unwrap();
    assert!(!shown.contains(path), "{shown}");
    assert!(
        other.ping().await.is_err(),
        "rollback closes the supplied pool"
    );

    let same = Database::connect(url("configured.sqlite")).await.unwrap();
    let (mut manager, booted) = boot(same).await;
    booted.expect("the same file passes the identity check");
    assert!(manager.readiness().is_ready());
    manager.shutdown().await.unwrap();
}

/// 被取消语句的归还检查要等它剩余的结果，名额最迟在归还检查期限处让出；关池等到这时，比十分之一窗口更长也不报超时。
#[tokio::test]
async fn shutdown_waits_for_a_release_check_behind_a_cancelled_statement() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap()
        .with_override("database.release_ping_timeout", "1s")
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

/// 命令进程换了工作目录时，相对路径的 `database.url` 指向不存在的文件：不新建空库，启动失败并写出绝对路径。
#[tokio::test]
async fn a_command_does_not_create_a_missing_relative_database_file() {
    let relative = format!("kxed-seaorm-command-{}.sqlite", std::process::id());
    let absolute = std::env::current_dir().unwrap().join(&relative);
    let repository = ConfigLoader::testing()
        .with_override("database.url", format!("sqlite://{relative}?mode=rwc"))
        .unwrap()
        .load()
        .unwrap();
    let mut command = PluginManager::new();
    command.provide_framework_state(repository).unwrap();
    command
        .provide_framework_state(kxed_core::command::CommandProcess)
        .unwrap();
    command.register(SeaOrmPlugin::new()).unwrap();
    let error = command
        .boot()
        .await
        .expect_err("a command refuses a missing file")
        .to_string();
    assert!(error.contains(&absolute.display().to_string()), "{error}");
    assert!(error.contains("absolute path"), "{error}");
    assert!(
        !absolute.exists(),
        "the command created {}",
        absolute.display()
    );
}
