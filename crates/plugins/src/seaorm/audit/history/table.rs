//! 审计日志表的建表语句，迁移、测试与授权审计建表共用，支持自定义 [`AuditTables`]。

use super::AuditTables;
use kxed_core::audit::{timestamp_type, SqlDialect, MAX_ACTOR_TYPE_BYTES};
use sea_orm::sea_query::{ColumnDef, Index, IndexCreateStatement, Table};
use sea_orm::{ConnectionTrait, DbErr, Statement};

#[cfg_attr(
    not(any(feature = "seaorm-migration", feature = "auth-sql", test)),
    allow(dead_code)
)]
const MAX_SUBJECT_BYTES: u32 = 64;
#[cfg_attr(
    not(any(feature = "seaorm-migration", feature = "auth-sql", test)),
    allow(dead_code)
)]
const MAX_KEY_BYTES: u32 = 255;

/// 使用默认表名创建审计日志表及主体查询索引；已存在时跳过。
#[cfg(test)]
pub(crate) async fn create(db: &impl ConnectionTrait, dialect: SqlDialect) -> Result<(), DbErr> {
    create_with(db, dialect, &AuditTables::default()).await
}

/// 使用指定 [`AuditTables`] 创建审计日志表及派生的主体查询索引；已存在时跳过。
#[cfg_attr(
    not(any(feature = "seaorm-migration", feature = "auth-sql", test)),
    allow(dead_code)
)]
pub async fn create_with(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
) -> Result<(), DbErr> {
    tables.validate()?;
    let table = tables.audit_log_iden();
    let index_name = tables.subject_index();
    let text = |bytes: u32| format!("VARCHAR({bytes})");
    let id = ColumnDef::new("id")
        .big_integer()
        .not_null()
        .primary_key()
        .to_owned();
    // MySQL 的 TEXT 只有 64 KiB，整行快照可能超出。
    let changes = if dialect.is_mysql_family() {
        "MEDIUMTEXT"
    } else {
        "TEXT"
    };
    let mut create = Table::create();
    create
        .table(table.clone())
        .if_not_exists()
        .col(id)
        .col(ColumnDef::new("kind").custom(text(16)).not_null())
        .col(
            ColumnDef::new("subject")
                .custom(text(MAX_SUBJECT_BYTES))
                .not_null(),
        )
        .col(
            ColumnDef::new("subject_id")
                .custom(text(MAX_KEY_BYTES))
                .not_null(),
        )
        .col(
            ColumnDef::new("tenant_id")
                .custom(text(MAX_KEY_BYTES))
                .not_null(),
        )
        .col(ColumnDef::new("action").custom(text(32)).not_null())
        .col(
            ColumnDef::new("changes")
                .custom(changes.to_owned())
                .not_null(),
        )
        .col(
            ColumnDef::new("actor_type")
                .custom(text(MAX_ACTOR_TYPE_BYTES as u32))
                .not_null(),
        )
        .col(
            ColumnDef::new("actor_id")
                .custom(text(MAX_KEY_BYTES))
                .not_null(),
        )
        .col(
            ColumnDef::new("created_at")
                .custom(timestamp_type(dialect).to_owned())
                .not_null(),
        );
    let mut index = Index::create();
    index
        .name(index_name)
        .table(table)
        .col("kind")
        .col("subject")
        .col("tenant_id")
        .col("subject_id")
        .col("created_at");
    let mut created_at_id = created_at_id_index_statement(tables);
    let mut actor_created_at_id = actor_created_at_id_index_statement(tables);
    // 四个文本列在 utf8mb4 下合计 2360 字节，低于 InnoDB 索引键的 3072 字节上限。
    // MySQL 与 TiDB 没有 CREATE INDEX IF NOT EXISTS，索引随建表语句一起写，表已存在时整条跳过。
    if dialect.is_mysql_family() {
        let ddl = super::comments::create_statement(dialect, tables);
        db.execute_unprepared(&ddl).await?;
        return super::comments::ensure(db, dialect, tables).await;
    }
    db.execute(&create).await?;
    db.execute(index.if_not_exists()).await?;
    db.execute(created_at_id.if_not_exists()).await?;
    db.execute(actor_created_at_id.if_not_exists()).await?;
    Ok(())
}

#[cfg_attr(
    not(any(feature = "seaorm-migration", feature = "auth-sql", test)),
    allow(dead_code)
)]
fn created_at_id_index_statement(tables: &AuditTables) -> IndexCreateStatement {
    let mut index = Index::create();
    index
        .name(tables.created_at_id_index())
        .table(tables.audit_log_iden())
        .col("created_at")
        .col("id");
    index
}

#[cfg_attr(
    not(any(feature = "seaorm-migration", feature = "auth-sql", test)),
    allow(dead_code)
)]
fn actor_created_at_id_index_statement(tables: &AuditTables) -> IndexCreateStatement {
    let mut index = Index::create();
    index
        .name(tables.actor_created_at_id_index())
        .table(tables.audit_log_iden())
        .col("actor_id")
        .col("created_at")
        .col("id");
    index
}

/// 为存量或新建审计日志表幂等补建 `(created_at, id)` 联合索引，兼容 SQLite / PostgreSQL / MySQL / TiDB。
#[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
pub async fn create_created_at_id_index_with(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
) -> Result<(), DbErr> {
    create_index_idempotent(
        db,
        dialect,
        tables,
        &tables.created_at_id_index(),
        "created_at, id",
        super::comments::CREATED_AT_ID_INDEX_COMMENT,
        created_at_id_index_statement(tables),
    )
    .await
}

/// 幂等移除 `(created_at, id)` 联合索引，保留审计日志表与数据。
#[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
pub async fn drop_created_at_id_index_with(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
) -> Result<(), DbErr> {
    drop_index_idempotent(db, dialect, tables, &tables.created_at_id_index()).await
}

/// 为存量或新建审计日志表幂等补建 `(actor_id, created_at, id)` 联合索引，兼容 SQLite / PostgreSQL / MySQL / TiDB。
#[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
pub async fn create_actor_created_at_id_index_with(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
) -> Result<(), DbErr> {
    create_index_idempotent(
        db,
        dialect,
        tables,
        &tables.actor_created_at_id_index(),
        "actor_id, created_at, id",
        super::comments::ACTOR_CREATED_AT_ID_INDEX_COMMENT,
        actor_created_at_id_index_statement(tables),
    )
    .await
}

/// 幂等移除 `(actor_id, created_at, id)` 联合索引，保留审计日志表与数据。
#[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
pub async fn drop_actor_created_at_id_index_with(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
) -> Result<(), DbErr> {
    drop_index_idempotent(db, dialect, tables, &tables.actor_created_at_id_index()).await
}

#[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
async fn create_index_idempotent(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
    index_name: &str,
    columns: &str,
    comment: &str,
    mut index: IndexCreateStatement,
) -> Result<(), DbErr> {
    tables.validate()?;
    if dialect.is_mysql_family() {
        if mysql_index_exists(db, &tables.audit_log, index_name).await? {
            return Ok(());
        }
        let sql = format!(
            "CREATE INDEX `{index_name}` ON `{}` ({columns}) COMMENT '{}'",
            tables.audit_log,
            crate::seaorm::sql::comments::escape(comment)
        );
        if let Err(error) = db.execute_unprepared(&sql).await {
            if is_duplicate_index_error(&error) {
                return Ok(());
            }
            return Err(error);
        }
        return Ok(());
    }
    db.execute(index.if_not_exists()).await?;
    Ok(())
}

#[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
async fn drop_index_idempotent(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
    index_name: &str,
) -> Result<(), DbErr> {
    tables.validate()?;
    if dialect.is_mysql_family() {
        if !mysql_index_exists(db, &tables.audit_log, index_name).await? {
            return Ok(());
        }
        db.execute(
            Index::drop()
                .name(index_name)
                .table(tables.audit_log_iden()),
        )
        .await?;
        return Ok(());
    }
    db.execute(
        Index::drop()
            .if_exists()
            .name(index_name)
            .table(tables.audit_log_iden()),
    )
    .await?;
    Ok(())
}

#[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
async fn mysql_index_exists(
    db: &impl ConnectionTrait,
    table_name: &str,
    index_name: &str,
) -> Result<bool, DbErr> {
    let sql = format!(
        "SELECT CAST(COUNT(*) AS SIGNED) FROM information_schema.statistics \
         WHERE table_schema = DATABASE() AND table_name = '{table_name}' AND index_name = '{index_name}'"
    );
    let stmt = Statement::from_string(db.get_database_backend(), sql);
    let count = db
        .query_one_raw(stmt)
        .await?
        .and_then(|row| row.try_get_by_index::<i64>(0).ok())
        .unwrap_or(0);
    Ok(count > 0)
}

#[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
fn is_duplicate_index_error(error: &DbErr) -> bool {
    let text = error.to_string().to_ascii_lowercase();
    text.contains("duplicate key name") || text.contains("1061")
}

#[cfg(test)]
pub(crate) async fn drop_table(db: &impl ConnectionTrait) -> Result<(), DbErr> {
    drop_table_with(db, &AuditTables::default()).await
}

#[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
pub async fn drop_table_with(db: &impl ConnectionTrait, tables: &AuditTables) -> Result<(), DbErr> {
    tables.validate()?;
    db.execute(Table::drop().table(tables.audit_log_iden()).if_exists())
        .await?;
    Ok(())
}

/// 为已存在的 MySQL / TiDB 审计日志表补齐表与列中文注释，并补建缺失索引；其余方言直接返回。
#[cfg_attr(
    not(any(feature = "seaorm-migration", feature = "auth-sql", test)),
    allow(dead_code)
)]
pub async fn ensure_comments_with(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
) -> Result<(), DbErr> {
    tables.validate()?;
    super::comments::ensure(db, dialect, tables).await
}
