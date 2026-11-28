use crate::seaorm::{migrate_serialized, MigrationLock, SerializedMigration};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbErr, Statement};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use std::sync::atomic::{AtomicU32, Ordering};

static APPLIED: AtomicU32 = AtomicU32::new(0);

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateNotes)]
    }
}

struct CreateNotes;

impl MigrationName for CreateNotes {
    fn name(&self) -> &str {
        "m20261009_000001_create_notes"
    }
}

/// 不带 `IF NOT EXISTS`：第二个进程若没有排队就重跑，这条 DDL 直接失败。
#[async_trait]
impl MigrationTrait for CreateNotes {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        APPLIED.fetch_add(1, Ordering::SeqCst);
        manager
            .get_connection()
            .execute_unprepared("CREATE TABLE notes (id INTEGER NOT NULL PRIMARY KEY)")
            .await
            .map(drop)
    }
}

fn sqlite_url(directory: &tempfile::TempDir) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("shared.sqlite").display()
    )
}

async fn count(db: &DatabaseConnection, sql: &str) -> i64 {
    let statement = Statement::from_string(db.get_database_backend(), sql);
    let row = db.query_one_raw(statement).await.unwrap().unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}

fn lock() -> MigrationLock {
    MigrationLock::new("kxed.seaorm.tests")
}

#[tokio::test(flavor = "multi_thread")]
async fn pools_migrating_together_apply_each_migration_once() {
    let directory = tempfile::tempdir().unwrap();
    let url = sqlite_url(&directory);
    // 先建好文件并切到 WAL：几个连接池同时首次切 WAL 会直接 BUSY，与迁移无关。
    let db = Database::connect(url.as_str()).await.unwrap();
    let starts: Vec<_> = (0..4)
        .map(|_| {
            let url = url.clone();
            tokio::spawn(async move {
                let db = Database::connect(url).await.unwrap();
                migrate_serialized::<Migrator>(&db, lock()).await
            })
        })
        .collect();
    for start in starts {
        start.await.unwrap().unwrap();
    }
    migrate_serialized::<Migrator>(&db, lock()).await.unwrap();
    assert_eq!(APPLIED.load(Ordering::SeqCst), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM seaql_migrations").await, 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM notes").await, 0);
}

#[tokio::test]
async fn an_aborted_migration_rolls_back_its_earlier_steps() {
    let directory = tempfile::tempdir().unwrap();
    let db = Database::connect(sqlite_url(&directory)).await.unwrap();
    let migration = SerializedMigration::begin(&db, lock()).await.unwrap();
    migration
        .transaction()
        .execute_unprepared("CREATE TABLE accounts (id INTEGER NOT NULL)")
        .await
        .unwrap();
    migration.abort().await.unwrap();
    let tables = "SELECT COUNT(*) FROM sqlite_master WHERE name = 'accounts'";
    assert_eq!(count(&db, tables).await, 0);
}

struct Failing;

#[async_trait]
impl MigratorTrait for Failing {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateThenFail)]
    }
}

struct CreateThenFail;

impl MigrationName for CreateThenFail {
    fn name(&self) -> &str {
        "m20261009_000002_create_then_fail"
    }
}

#[async_trait]
impl MigrationTrait for CreateThenFail {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE TABLE partial (id INTEGER NOT NULL)")
            .await?;
        Err(DbErr::Custom("injected migration failure".into()))
    }
}

/// 失败的迁移整体回滚，IMMEDIATE 写锁随事务结束释放：同一库上的下一次迁移立即取得锁。
#[tokio::test]
async fn a_failed_migration_rolls_back_and_releases_the_lock() {
    let directory = tempfile::tempdir().unwrap();
    let db = Database::connect(sqlite_url(&directory)).await.unwrap();
    let error = migrate_serialized::<Failing>(&db, lock())
        .await
        .expect_err("the injected failure must surface");
    assert!(
        error.to_string().contains("injected migration failure"),
        "{error}"
    );
    let partial = "SELECT COUNT(*) FROM sqlite_master WHERE name = 'partial'";
    assert_eq!(count(&db, partial).await, 0);

    let other = Database::connect(sqlite_url(&directory)).await.unwrap();
    let next = SerializedMigration::begin(&other, lock()).await.unwrap();
    next.transaction()
        .execute_unprepared("CREATE TABLE accounts (id INTEGER NOT NULL)")
        .await
        .unwrap();
    next.abort().await.unwrap();
}

/// abort 之后锁立即可取，另一个连接池上的迁移不必等前一个连接关闭。
#[tokio::test]
async fn an_aborted_migration_releases_the_lock() {
    let directory = tempfile::tempdir().unwrap();
    let first = Database::connect(sqlite_url(&directory)).await.unwrap();
    let second = Database::connect(sqlite_url(&directory)).await.unwrap();
    SerializedMigration::begin(&first, lock())
        .await
        .unwrap()
        .abort()
        .await
        .unwrap();
    SerializedMigration::begin(&second, lock())
        .await
        .expect("the aborted migration released the write lock")
        .abort()
        .await
        .unwrap();
}

fn manager_for(url: &str, plugin: crate::seaorm::SeaOrmPlugin) -> kxed_core::plugin::PluginManager {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = kxed_core::plugin::PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(plugin).unwrap();
    manager
}

struct PluginMigrator;

#[async_trait]
impl MigratorTrait for PluginMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateTickets)]
    }
}

struct CreateTickets;

impl MigrationName for CreateTickets {
    fn name(&self) -> &str {
        "m20261010_000001_create_tickets"
    }
}

/// 不带 `IF NOT EXISTS`：第二次启动若重跑迁移，这条 DDL 直接失败。
#[async_trait]
impl MigrationTrait for CreateTickets {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE TABLE tickets (id INTEGER NOT NULL PRIMARY KEY)")
            .await
            .map(drop)
    }
}

/// `SeaOrmPlugin::migrate` 在发布连接之前迁移：boot 返回时业务表已存在，第二次启动不重做。
#[tokio::test]
async fn the_plugin_migrates_before_publishing_the_connection() {
    let directory = tempfile::tempdir().unwrap();
    let url = sqlite_url(&directory);
    for _ in 0..2 {
        let plugin = crate::seaorm::SeaOrmPlugin::new().migrate::<PluginMigrator>(lock());
        let mut manager = manager_for(&url, plugin);
        manager.boot().await.unwrap();
        let db = manager.app_state().require::<DatabaseConnection>().unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM tickets").await, 0);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM seaql_migrations").await, 1);
        manager.shutdown().await.unwrap();
    }
}

/// 迁移失败时启动失败、不发布连接，错误带出迁移的原因。
#[tokio::test]
async fn a_failed_plugin_migration_fails_the_start() {
    let directory = tempfile::tempdir().unwrap();
    let plugin = crate::seaorm::SeaOrmPlugin::new().migrate::<Failing>(lock());
    let mut manager = manager_for(&sqlite_url(&directory), plugin);
    let error = manager.boot().await.expect_err("the migration fails");
    assert!(
        error.to_string().contains("injected migration failure"),
        "{error}"
    );
    assert!(manager.app_state().get::<DatabaseConnection>().is_none());
}

#[tokio::test]
async fn a_lock_name_longer_than_get_lock_accepts_is_rejected() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let error = SerializedMigration::begin(&db, MigrationLock::new("m".repeat(65)))
        .await
        .err()
        .expect("a 65 character lock name must be rejected");
    assert!(error.to_string().contains("1..=64"), "{error}");
}
