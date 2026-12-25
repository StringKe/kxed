use super::{AuditTables, DEFAULT_AUDIT_LOG_TABLE, append_only, table};
use sea_orm::DbErr;
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 默认表名（`kxed_audit_log`）的审计日志表迁移：并入应用 `Migrator::migrations()` 最前面，与业务表在同一迁移锁下执行；`down` 删除该表及全部审计日志。
pub fn history_migrations() -> Vec<Box<dyn MigrationTrait>> {
    history_migrations_with(AuditTables::default())
}

/// 指定 [`AuditTables`] 的审计日志表迁移（含存量库补建 `(created_at, id)` 与 `(actor_id, created_at, id)` 联合索引的增量幂等迁移）。
pub fn history_migrations_with(tables: AuditTables) -> Vec<Box<dyn MigrationTrait>> {
    let create_name = if tables.audit_log == DEFAULT_AUDIT_LOG_TABLE {
        "m20261022_000001_kxed_audit_log".to_owned()
    } else {
        format!("m20261022_000001_{}", tables.audit_log)
    };
    let index_name = if tables.audit_log == DEFAULT_AUDIT_LOG_TABLE {
        "m20261211_000001_kxed_audit_log_created_at_id".to_owned()
    } else {
        format!("m20261211_000001_{}_created_at_id", tables.audit_log)
    };
    let actor_index_name = if tables.audit_log == DEFAULT_AUDIT_LOG_TABLE {
        "m20261211_000002_kxed_audit_log_actor_created_at_id".to_owned()
    } else {
        format!("m20261211_000002_{}_actor_created_at_id", tables.audit_log)
    };
    let comments_name = if tables.audit_log == DEFAULT_AUDIT_LOG_TABLE {
        "m20261220_000001_kxed_audit_log_comments".to_owned()
    } else {
        format!("m20261220_000001_{}_comments", tables.audit_log)
    };
    vec![
        Box::new(AuditLogTable {
            tables: tables.clone(),
            name: create_name,
        }),
        Box::new(AuditLogCreatedAtIdIndex {
            tables: tables.clone(),
            name: index_name,
        }),
        Box::new(AuditLogActorCreatedAtIdIndex {
            tables: tables.clone(),
            name: actor_index_name,
        }),
        Box::new(AuditLogComments {
            tables,
            name: comments_name,
        }),
    ]
}

/// 为默认 `kxed_audit_log` 安装只追加触发器的迁移，置于 [`history_migrations`] 之后：拦截 UPDATE 与 DELETE（PostgreSQL 同时拦截 TRUNCATE）。
/// 支持 PostgreSQL、MySQL 与 SQLite，TiDB 上 `up` 返回错误；`down` 仅移除触发器并保留表与审计日志。
pub fn append_only_migrations() -> Vec<Box<dyn MigrationTrait>> {
    append_only_migrations_with(AuditTables::default())
}

/// 为指定 [`AuditTables`] 安装只追加触发器的迁移。
pub fn append_only_migrations_with(tables: AuditTables) -> Vec<Box<dyn MigrationTrait>> {
    let name = if tables.audit_log == DEFAULT_AUDIT_LOG_TABLE {
        "m20261125_000001_kxed_audit_log_append_only".to_owned()
    } else {
        format!("m20261125_000001_{}_append_only", tables.audit_log)
    };
    vec![Box::new(AppendOnly { tables, name })]
}

struct AuditLogTable {
    tables: AuditTables,
    name: String,
}

impl MigrationName for AuditLogTable {
    fn name(&self) -> &str {
        &self.name
    }
}

#[async_trait]
impl MigrationTrait for AuditLogTable {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::connection::dialect::detect(db).await?;
        table::create_with(db, dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        table::drop_table_with(manager.get_connection(), &self.tables).await
    }
}

struct AuditLogCreatedAtIdIndex {
    tables: AuditTables,
    name: String,
}

impl MigrationName for AuditLogCreatedAtIdIndex {
    fn name(&self) -> &str {
        &self.name
    }
}

#[async_trait]
impl MigrationTrait for AuditLogCreatedAtIdIndex {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::connection::dialect::detect(db).await?;
        table::create_created_at_id_index_with(db, dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::connection::dialect::detect(db).await?;
        table::drop_created_at_id_index_with(db, dialect, &self.tables).await
    }
}

struct AuditLogActorCreatedAtIdIndex {
    tables: AuditTables,
    name: String,
}

impl MigrationName for AuditLogActorCreatedAtIdIndex {
    fn name(&self) -> &str {
        &self.name
    }
}

#[async_trait]
impl MigrationTrait for AuditLogActorCreatedAtIdIndex {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::connection::dialect::detect(db).await?;
        table::create_actor_created_at_id_index_with(db, dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::connection::dialect::detect(db).await?;
        table::drop_actor_created_at_id_index_with(db, dialect, &self.tables).await
    }
}

struct AppendOnly {
    tables: AuditTables,
    name: String,
}

impl MigrationName for AppendOnly {
    fn name(&self) -> &str {
        &self.name
    }
}

#[async_trait]
impl MigrationTrait for AppendOnly {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::connection::dialect::detect(db).await?;
        append_only::create_with(db, dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::connection::dialect::detect(db).await?;
        append_only::drop_triggers_with(db, dialect, &self.tables).await
    }
}

struct AuditLogComments {
    tables: AuditTables,
    name: String,
}

impl MigrationName for AuditLogComments {
    fn name(&self) -> &str {
        &self.name
    }
}

#[async_trait]
impl MigrationTrait for AuditLogComments {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::connection::dialect::detect(db).await?;
        table::ensure_comments_with(db, dialect, &self.tables).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
