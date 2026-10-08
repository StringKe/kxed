use super::entity;
use kxed_plugin_seaorm::sea_orm::{DatabaseConnection, DbErr};
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed_plugin_seaorm::{dialect, migrate_serialized, MigrationLock};

/// 多副本同时首启时只有取得迁移锁的进程建表，其余进程拿到锁时看到迁移已记录。
pub async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    migrate_serialized::<Migrator>(db, MigrationLock::new("plugin_stack.notes.migrations")).await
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
