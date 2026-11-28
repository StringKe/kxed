use super::{append_only, table};
use sea_orm::DbErr;
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// `kxed_audit_log` 审计日志表迁移：并入应用 `Migrator::migrations()` 最前面，与业务表在同一迁移锁下执行；`down` 删除该表及全部审计日志。
pub fn history_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(AuditLogTable)]
}

/// 为 `kxed_audit_log` 安装只追加触发器的迁移，置于 [`history_migrations`] 之后：拦截 UPDATE 与 DELETE（PostgreSQL 同时拦截 TRUNCATE）。
/// 支持 PostgreSQL、MySQL 与 SQLite，TiDB 上 `up` 返回错误；`down` 仅移除触发器并保留表与审计日志。
pub fn append_only_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(AppendOnly)]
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
        let dialect = crate::seaorm::connection::dialect::detect(db).await?;
        table::create(db, dialect).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        table::drop_table(manager.get_connection()).await
    }
}

struct AppendOnly;

impl MigrationName for AppendOnly {
    fn name(&self) -> &str {
        "m20261125_000001_kxed_audit_log_append_only"
    }
}

#[async_trait]
impl MigrationTrait for AppendOnly {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        append_only::create(db, crate::seaorm::connection::dialect::detect(db).await?).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        append_only::drop_triggers(db, crate::seaorm::connection::dialect::detect(db).await?).await
    }
}
