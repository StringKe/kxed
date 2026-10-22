use super::table;
use sea_orm::DbErr;
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// `kxed_audit_log` 的迁移。应用把它并进自己的 `Migrator::migrations()` 最前面，与业务表在同一把迁移锁下执行；
/// `down` 删除这张表连同其中的全部历史。
pub fn history_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(AuditLogTable)]
}

struct AuditLogTable;

impl MigrationName for AuditLogTable {
    fn name(&self) -> &str {
        "m20261022_000001_kxed_audit_log"
    }
}

#[async_trait]
impl MigrationTrait for AuditLogTable {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::dialect::detect(db).await?;
        table::create(db, dialect).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        table::drop_table(manager.get_connection()).await
    }
}
