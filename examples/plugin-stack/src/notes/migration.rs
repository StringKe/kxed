use super::entity;
use kxed_plugin_seaorm::sea_orm::{DatabaseConnection, DbErr};
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed_plugin_seaorm::{dialect, migrate_serialized, MigrationLock};

/// 多副本同时首启时只有取得迁移锁的进程建表，其余进程拿到锁时看到迁移已记录。
pub(crate) fn migration_lock() -> MigrationLock {
    MigrationLock::new("plugin_stack.notes.migrations")
}

/// 与 `SeaOrmPlugin::migrate` 执行同一组迁移，供测试直接对一个连接池迁移。
pub async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    migrate_serialized::<Migrator>(db, migration_lock()).await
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

    /// `migrate down` 只回滚实现了 `down` 的迁移；这里连同表里的数据一起删除。
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(entity::drop_table()).await
    }
}
