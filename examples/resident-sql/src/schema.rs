//! 计数器表由启动迁移建出，迁移失败即启动失败；`activate` 只认领行，不在每次激活时执行 DDL。

use super::store;
use kxed::plugin::{Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun};
use kxed::plugins::seaorm::sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, SqliteTransactionMode,
    TransactionOptions, TransactionTrait,
};
use kxed::plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed::plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed::plugins::seaorm::SeaOrmPlugin;

/// 与框架内部表不同的 advisory lock 键，两个 i32 取自 ASCII `resi` 与 `kxed`。
const MIGRATION_LOCK: &str = "SELECT pg_advisory_xact_lock(1919251305, 1803052388)";

pub(crate) struct SchemaPlugin;

impl Plugin for SchemaPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<SeaOrmPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let db = ctx.require_state::<DatabaseConnection>()?;
        migrate(&db).await.map_err(|error| {
            PluginError::message(format!("resident_counters migration failed: {error}"))
        })
    }
}

/// 多个进程同时首启时迁移要串行：SQLite 由 IMMEDIATE 事务排队写锁；PostgreSQL 的
/// `CREATE TABLE IF NOT EXISTS` 在并发会话间不是原子的，先在同一事务里取 advisory lock。
pub(crate) async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let options = TransactionOptions {
        sqlite_transaction_mode: (backend == DatabaseBackend::Sqlite)
            .then_some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let schema = db.begin_with_options(options).await?;
    if backend == DatabaseBackend::Postgres {
        schema.execute_unprepared(MIGRATION_LOCK).await?;
    }
    Migrator::up(&schema, None).await?;
    schema.commit().await
}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateCounters)]
    }
}

struct CreateCounters;

impl MigrationName for CreateCounters {
    fn name(&self) -> &str {
        "m20261008_000001_create_resident_counters"
    }
}

#[async_trait]
impl MigrationTrait for CreateCounters {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.create_table(store::create_table()).await
    }
}
