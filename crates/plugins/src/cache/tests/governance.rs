use crate::cache::CachePlugin;
use crate::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};

async fn table_exists(db: &DatabaseConnection, table: &str) -> bool {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?",
            [table.into()],
        ))
        .await
        .unwrap();
    row.is_some()
}

#[tokio::test]
async fn command_process_skips_cache_ddl_while_normal_start_creates_tables() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("cache_cmd.sqlite").display()
    );
    // 先创建空文件满足 CommandProcess 对相对/本地库文件存在性的检查。
    std::fs::File::create(dir.path().join("cache_cmd.sqlite")).unwrap();

    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("database.url", url.as_str())
        .unwrap()
        .with_override("cache.backend", "database")
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.provide_framework_state(CommandProcess).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();

    let db = manager.app_state().require::<DatabaseConnection>().unwrap();
    assert!(!table_exists(&db, "kxed_cache_entries").await);
    assert!(!table_exists(&db, "kxed_cache_locks").await);
    manager.shutdown().await.unwrap();

    // 正常服务启动仍按既有行为自动建表。
    let mut running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .config_override("cache.backend", "database")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let db = running.require_state::<DatabaseConnection>().unwrap();
    assert!(table_exists(&db, "kxed_cache_entries").await);
    running.shutdown().await.unwrap();
}

#[cfg(feature = "seaorm-migration")]
#[tokio::test]
async fn plugin_migrations_publish_only_when_sql_backend_is_active() {
    let dir = tempfile::tempdir().unwrap();
    let mem_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("cache_mem_mig.sqlite").display()
    );
    let mut mem = PluginHarness::new()
        .config_override("database.url", mem_url.as_str())
        .config_override("cache.backend", "memory")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.cache.mem")))
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let migrations = mem.require_state::<SeaOrmMigrations>().unwrap();
    assert!(
        migrations.plugin_migration_names().is_empty(),
        "memory backend must not publish SQL cache migrations: {:?}",
        migrations.plugin_migration_names()
    );
    let db = mem.require_state::<DatabaseConnection>().unwrap();
    assert!(!table_exists(&db, "kxed_cache_entries").await);
    mem.shutdown().await.unwrap();

    let sql_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("cache_sql_mig.sqlite").display()
    );
    let mut sql = PluginHarness::new()
        .config_override("database.url", sql_url.as_str())
        .config_override("cache.backend", "database")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.cache.sql")))
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let migrations = sql.require_state::<SeaOrmMigrations>().unwrap();
    assert!(
        migrations
            .plugin_migration_names()
            .iter()
            .any(|name| name.contains("kxed_cache_tables"))
    );
    let db = sql.require_state::<DatabaseConnection>().unwrap();
    assert!(table_exists(&db, "kxed_cache_entries").await);
    sql.shutdown().await.unwrap();
}
