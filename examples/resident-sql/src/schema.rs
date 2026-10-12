//! 计数器表由启动迁移建出，迁移失败即启动失败；`activate` 只认领行，不在每次激活时执行 DDL。

use super::store;
use kxed::plugins::seaorm::async_trait;
#[cfg(test)]
use kxed::plugins::seaorm::migrate_serialized;
#[cfg(test)]
use kxed::plugins::seaorm::sea_orm::DatabaseConnection;
use kxed::plugins::seaorm::sea_orm::DbErr;
use kxed::plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed::plugins::seaorm::MigrationLock;

/// 多个进程同时首启时只有取得锁的进程执行迁移，其余进程拿到锁时迁移已经记录。
pub(crate) fn lock() -> MigrationLock {
    MigrationLock::new("resident_sql.migrations")
}

#[cfg(test)]
pub(crate) async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    migrate_serialized::<Migrator>(db, lock()).await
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

    /// `migrate down` 只回滚实现了 `down` 的迁移；这里连同计数行一起删除。
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(store::drop_table()).await
    }
}
