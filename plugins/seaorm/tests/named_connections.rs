//! `database.connections.<name>`：随 plugin 建池与关池，`ctx.db_of(name)` 取用，两库互不可见；
//! 配错时 `config check` 与启动给出同一结论且不带连接串，任一具名连接建不起来时启动失败并关掉已建的池。
#![cfg(feature = "sqlite")]

use kxed_core::plugin::{Plugin, PluginError, PluginManager, PluginPhase, ProcessLocalProbe};
use kxed_core::{AppCtx, ConfigLoader, ConfigRepository, StatusCode};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DbBackend, Statement};
use kxed_plugin_seaorm::{AppCtxDatabase, SeaOrmPlugin, DATABASE_CONNECTION_UNKNOWN};

fn repository(analytics: &str) -> ConfigRepository {
    ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.connections.analytics.url", analytics)
        .unwrap()
        .with_override("database.connections.analytics.max_connections", 2)
        .unwrap()
        .load()
        .unwrap()
}

async fn boot(repository: ConfigRepository) -> Result<PluginManager, PluginError> {
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await?;
    Ok(manager)
}

#[tokio::test]
async fn named_connections_are_separate_databases() {
    let mut manager = boot(repository("sqlite::memory:")).await.unwrap();
    let ctx = AppCtx::new(manager.app_state());
    let analytics = ctx.db_of("analytics").unwrap();
    analytics
        .execute_unprepared("CREATE TABLE visits (path TEXT NOT NULL)")
        .await
        .unwrap();
    analytics
        .execute_unprepared("INSERT INTO visits (path) VALUES ('/')")
        .await
        .unwrap();
    let count = Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) AS n FROM visits");
    let row = analytics
        .query_one_raw(count.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<i64>("", "n").unwrap(), 1);
    let main = ctx.db().unwrap();
    assert!(
        main.query_one_raw(count).await.is_err(),
        "the main database does not see the analytics tables"
    );

    let error = ctx.db_of("reports").unwrap_err();
    assert_eq!(
        (error.status(), error.code()),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some(DATABASE_CONNECTION_UNKNOWN)
        )
    );
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_misconfigured_named_connection_fails_the_check_and_start_alike() {
    let repository = repository("oracle://scott:hunter2@db.internal/app");
    let probe = ProcessLocalProbe::new(repository.clone(), Vec::new());
    let checked = <SeaOrmPlugin as Plugin>::check_type_config(&probe)
        .expect_err("the config check rejects the analytics url")
        .to_string();
    assert!(checked.contains("connections.analytics"), "{checked}");
    assert!(!checked.contains("hunter2"), "{checked}");

    let Err(error) = boot(repository).await else {
        panic!("startup accepted an unsupported analytics url");
    };
    let started = error.to_string();
    assert!(
        matches!(
            error,
            PluginError::Lifecycle {
                phase: PluginPhase::Build,
                ..
            }
        ),
        "{started}"
    );
    assert!(started.contains("connections.analytics"), "{started}");
    assert!(!started.contains("hunter2"), "{started}");
}

/// 具名连接建不起来时启动失败，已建的主池随之关闭，关闭失败会出现在错误里。
#[tokio::test]
async fn a_named_connection_that_cannot_connect_fails_startup() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("absent").join("analytics.sqlite");
    let url = format!("sqlite://{}?mode=rwc", missing.display());
    let Err(error) = boot(repository(&url)).await else {
        panic!("startup accepted an analytics database in a missing directory");
    };
    let started = error.to_string();
    assert!(started.contains("named database `analytics`"), "{started}");
    assert!(!started.contains("rollback also failed"), "{started}");
}
