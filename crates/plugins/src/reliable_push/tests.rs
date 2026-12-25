use super::*;
use kxed_core::ConfigLoader;
use kxed_core::plugin::PluginId;

fn probe_with(overrides: &[(&str, &str)], registered: &[PluginId]) -> ProcessLocalProbe {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    let repo = loader.load().unwrap();
    ProcessLocalProbe::new(repo, registered.to_vec())
}

#[test]
fn database_backend_without_seaorm_plugin_fails_config_check() {
    let probe = probe_with(&[("reliable_push.backend", "sql")], &[]);
    let error = ReliablePushPlugin::check_type_config(&probe)
        .expect_err("database backend without SeaOrmPlugin must fail");
    assert!(
        error.to_string().contains("SeaOrmPlugin"),
        "error should guide SeaOrmPlugin registration: {error}"
    );
}

#[cfg(feature = "seaorm-sqlite")]
#[test]
fn database_backend_reports_process_local_for_sqlite_memory_and_shared_for_file_db() {
    let registered = [PluginId::of::<crate::seaorm::SeaOrmPlugin>()];
    let sqlite_probe = probe_with(
        &[
            ("reliable_push.backend", "database"),
            ("database.url", "sqlite::memory:"),
        ],
        &registered,
    );
    let surfaces = ReliablePushPlugin::new()
        .process_local_surfaces(&sqlite_probe)
        .unwrap();
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].surface, ProcessLocalSurface::ReliablePush);

    let file_probe = probe_with(
        &[
            ("reliable_push.backend", "sql"),
            ("database.url", "sqlite:///tmp/kxed-reliable-push-shared.db"),
        ],
        &registered,
    );
    let shared = ReliablePushPlugin::new()
        .process_local_surfaces(&file_probe)
        .unwrap();
    assert!(
        shared.is_empty(),
        "non-memory database is not process-local"
    );
}

#[cfg(feature = "seaorm-sqlite")]
async fn sqlite_table_exists(db: &sea_orm::DatabaseConnection, table: &str) -> bool {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    db.query_one_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?",
        [table.into()],
    ))
    .await
    .unwrap()
    .is_some()
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn command_process_skips_reliable_push_ddl() {
    use crate::seaorm::SeaOrmPlugin;
    use kxed_core::command::CommandProcess;
    use kxed_core::plugin::PluginManager;
    use kxed_core::testing::PluginHarness;

    let dir = tempfile::tempdir().unwrap();
    let db_file = dir.path().join("push_cmd.sqlite");
    std::fs::File::create(&db_file).unwrap();
    let url = format!("sqlite://{}?mode=rwc", db_file.display());

    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("database.url", url.as_str())
        .unwrap()
        .with_override("reliable_push.backend", "database")
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.provide_framework_state(CommandProcess).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.register(ReliablePushPlugin::new()).unwrap();
    manager.boot().await.unwrap();

    let db = manager
        .app_state()
        .require::<sea_orm::DatabaseConnection>()
        .unwrap();
    assert!(!sqlite_table_exists(&db, "kxed_reliable_push_topics").await);
    manager.shutdown().await.unwrap();

    let mut running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .config_override("reliable_push.backend", "database")
        .plugin(SeaOrmPlugin::new())
        .plugin(ReliablePushPlugin::new())
        .boot()
        .await
        .unwrap();
    let db = running
        .require_state::<sea_orm::DatabaseConnection>()
        .unwrap();
    assert!(sqlite_table_exists(&db, "kxed_reliable_push_topics").await);
    running.shutdown().await.unwrap();
}

#[cfg(all(feature = "seaorm-sqlite", feature = "seaorm-migration"))]
#[tokio::test]
async fn reliable_push_plugin_migrations_publish_only_when_sql_backend_is_active() {
    use crate::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
    use kxed_core::testing::PluginHarness;

    let dir = tempfile::tempdir().unwrap();
    let mem_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("push_mem_mig.sqlite").display()
    );
    let mut mem = PluginHarness::new()
        .config_override("database.url", mem_url.as_str())
        .config_override("reliable_push.backend", "memory")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.push.mem")))
        .plugin(ReliablePushPlugin::new())
        .boot()
        .await
        .unwrap();
    let migrations = mem.require_state::<SeaOrmMigrations>().unwrap();
    assert!(migrations.plugin_migration_names().is_empty());
    let db = mem.require_state::<sea_orm::DatabaseConnection>().unwrap();
    assert!(!sqlite_table_exists(&db, "kxed_reliable_push_topics").await);
    mem.shutdown().await.unwrap();

    let sql_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("push_sql_mig.sqlite").display()
    );
    let mut sql = PluginHarness::new()
        .config_override("database.url", sql_url.as_str())
        .config_override("reliable_push.backend", "sql")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.push.sql")))
        .plugin(ReliablePushPlugin::new())
        .boot()
        .await
        .unwrap();
    let migrations = sql.require_state::<SeaOrmMigrations>().unwrap();
    assert!(
        migrations
            .plugin_migration_names()
            .iter()
            .any(|name| name.contains("reliable_push_tables"))
    );
    let db = sql.require_state::<sea_orm::DatabaseConnection>().unwrap();
    assert!(sqlite_table_exists(&db, "kxed_reliable_push_topics").await);
    sql.shutdown().await.unwrap();
}
