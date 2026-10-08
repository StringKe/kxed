use super::entity;
use kxed_plugin_seaorm::dialect;
use kxed_plugin_seaorm::sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, SqliteTransactionMode,
    TransactionOptions, TransactionTrait,
};
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};

/// 与 auth、session、task schema 不同的 advisory lock 键，两个 i32 取自 ASCII `note` 与 `kxed`。
const MIGRATION_LOCK: &str = "SELECT pg_advisory_xact_lock(1852798053, 1803052388)";

/// 多副本同时首启时迁移要串行：SQLite 由 IMMEDIATE 事务排队写锁；PostgreSQL 的
/// `CREATE TABLE IF NOT EXISTS` 在并发会话间不是原子的，先在同一事务里取 advisory lock。
pub async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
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
        vec![Box::new(CreateNotes)]
    }
}

struct CreateNotes;

impl MigrationName for CreateNotes {
    fn name(&self) -> &str {
        "m20261008_000001_create_notes"
    }
}

#[async_trait]
impl MigrationTrait for CreateNotes {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let dialect = dialect(manager.get_connection()).await?;
        manager.create_table(entity::create_table(dialect)).await
    }
}
