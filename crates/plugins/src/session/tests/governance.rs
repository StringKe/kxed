use crate::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
use crate::session::SessionPlugin;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};

async fn has_table(db: &DatabaseConnection, table: &str) -> bool {
    db.query_one_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?",
        [table.into()],
    ))
    .await
    .unwrap()
    .is_some()
}

#[cfg(feature = "seaorm-migration")]
#[tokio::test]
async fn session_plugin_migrations_publish_only_when_sql_backend_is_active_and_skip_command_ddl() {
    let dir = tempfile::tempdir().unwrap();
    let mem_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("sess_mem.sqlite").display()
    );
    let mut mem = PluginHarness::new()
        .config_override("database.url", mem_url.as_str())
        .config_override("session.backend", "memory")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.sess.mem")))
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .unwrap();
    let migrations = mem.require_state::<SeaOrmMigrations>().unwrap();
    assert!(migrations.plugin_migration_names().is_empty());
    let db = mem.require_state::<DatabaseConnection>().unwrap();
    assert!(!has_table(&db, "kxed_session_records").await);
    mem.shutdown().await.unwrap();

    let sql_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("sess_sql.sqlite").display()
    );
    let mut sql = PluginHarness::new()
        .config_override("database.url", sql_url.as_str())
        .config_override("session.backend", "database")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.sess.sql")))
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .unwrap();
    let migrations = sql.require_state::<SeaOrmMigrations>().unwrap();
    assert!(
        migrations
            .plugin_migration_names()
            .iter()
            .any(|name| name.contains("kxed_session_tables"))
    );
    let db = sql.require_state::<DatabaseConnection>().unwrap();
    assert!(has_table(&db, "kxed_session_records").await);
    sql.shutdown().await.unwrap();

    // CommandProcess 下 start() 不执行建表 DDL。
    let cmd_file = dir.path().join("sess_cmd.sqlite");
    std::fs::File::create(&cmd_file).unwrap();
    let cmd_url = format!("sqlite://{}?mode=rwc", cmd_file.display());
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("database.url", cmd_url.as_str())
        .unwrap()
        .with_override("session.backend", "database")
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.provide_framework_state(CommandProcess).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.register(SessionPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let db = manager.app_state().require::<DatabaseConnection>().unwrap();
    assert!(!has_table(&db, "kxed_session_records").await);
    manager.shutdown().await.unwrap();
}
