//! 计数器表由启动迁移建出，迁移失败即启动失败；`activate` 只认领行，不在每次激活时执行 DDL。

use super::store;
use kxed::plugin::{Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun};
use kxed::plugins::seaorm::sea_orm::{DatabaseConnection, DbErr};
use kxed::plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed::plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed::plugins::seaorm::{migrate_serialized, MigrationLock, SeaOrmPlugin};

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

/// 多个进程同时首启时只有取得锁的进程执行迁移，其余进程拿到锁时迁移已经记录。
pub(crate) async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    migrate_serialized::<Migrator>(db, MigrationLock::new("resident_sql.migrations")).await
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
