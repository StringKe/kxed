#![cfg(feature = "seaorm-sqlite")]

use super::super::*;
use kxed_core::plugin::PluginManager;
use kxed_core::{ConfigLoader, ConfigRepository};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::fs;

async fn journal_mode(repository: ConfigRepository) -> String {
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();
    let mode = mode_of(&connection).await;
    manager.shutdown().await.unwrap();
    mode
}

async fn mode_of(connection: &DatabaseConnection) -> String {
    let row = connection
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA journal_mode",
        ))
        .await
        .unwrap()
        .expect("PRAGMA journal_mode returns one row");
    row.try_get::<String>("", "journal_mode").unwrap()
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
            .config::<DatabaseConfig>()
            .err()
            .expect("must fail closed")
            .to_string();
        assert!(error.contains("config section database"), "{error}");
        assert!(!error.contains("secret"), "{error}");
    }
}

/// 多个进程同时首次打开同一新文件并切 WAL：锁升级返回的 BUSY 在 `connect` 内重试，全部连接成功且都处于 WAL。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_first_connects_to_one_wal_file_all_succeed() {
    for round in 0..5 {
        let root = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite:{}?mode=rwc",
            root.path().join(format!("shared-{round}.db")).display()
        );
        let config = ConfigLoader::testing()
            .with_override("database.url", url)
            .unwrap()
            .with_override("database.sqlite_journal_mode", "wal")
            .unwrap()
            .with_override("database.max_connections", 2)
            .unwrap()
            .load()
            .unwrap()
            .config::<DatabaseConfig>()
            .unwrap();
        let connects = (0..8).map(|_| {
            let config = config.clone();
            tokio::spawn(async move { config.connect().await })
        });
        for connect in connects.collect::<Vec<_>>() {
            let connection = connect
                .await
                .unwrap()
                .expect("a concurrent first connect must succeed");
            assert_eq!(mode_of(&connection).await, "wal");
            connection.close().await.unwrap();
        }
    }
}
