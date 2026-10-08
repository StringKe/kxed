//! 文章表由启动迁移建出，迁移失败即启动失败。

use crate::article;
use kxed::plugins::seaorm::sea_orm::{DatabaseConnection, DbErr};
use kxed::plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed::plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed::plugins::seaorm::{migrate_serialized, MigrationLock};

/// 多个进程同时首启时只有取得迁移锁的进程建表，其余进程拿到锁时看到迁移已记录。
pub(crate) async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    migrate_serialized::<Migrator>(db, MigrationLock::new("search_example.migrations")).await
}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateArticles)]
    }
}

struct CreateArticles;

impl MigrationName for CreateArticles {
    fn name(&self) -> &str {
        "m20261008_000001_create_articles"
    }
}

#[async_trait]
impl MigrationTrait for CreateArticles {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.create_table(article::create_table()).await
    }
}
