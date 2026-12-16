use crate::seaorm::connection::cause;
use sea_orm::DbErr;
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 为每条迁移自动记录失败的迁移名、方向与脱敏数据库原始错误，避免 TiDB 等后端上仅见笼统 `HY000`。
pub(super) struct TracedMigration(pub(super) Box<dyn MigrationTrait>);

impl MigrationName for TracedMigration {
    fn name(&self) -> &str {
        self.0.name()
    }
}

#[async_trait]
impl MigrationTrait for TracedMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.0.up(manager).await.inspect_err(|error| {
            cause::warn_migration(
                "database migration step failed",
                Some(self.0.name()),
                Some("up"),
                error,
            );
        })
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.0.down(manager).await.inspect_err(|error| {
            cause::warn_migration(
                "database migration step failed",
                Some(self.0.name()),
                Some("down"),
                error,
            );
        })
    }

    fn use_transaction(&self) -> Option<bool> {
        self.0.use_transaction()
    }
}
