//! `kxed_audit_log` 的建表语句，迁移与测试建表共用。

use kxed_core::audit::{timestamp_type, SqlDialect, MAX_ACTOR_TYPE_BYTES};
use sea_orm::sea_query::{ColumnDef, Index, Table};
use sea_orm::{ConnectionTrait, DbErr};

const TABLE: &str = "kxed_audit_log";
const SUBJECT_INDEX: &str = "kxed_audit_log_subject";
const MAX_SUBJECT_BYTES: u32 = 64;
const MAX_KEY_BYTES: u32 = 255;

/// 创建审计日志表及主体查询索引；已存在时跳过，供迁移与测试建表共用。
pub(crate) async fn create(db: &impl ConnectionTrait, dialect: SqlDialect) -> Result<(), DbErr> {
    let text = |bytes: u32| format!("VARCHAR({bytes})");
    let id = if dialect == SqlDialect::Sqlite {
        ColumnDef::new("id")
            .integer()
            .not_null()
            .auto_increment()
            .primary_key()
            .to_owned()
    } else {
        ColumnDef::new("id")
            .big_integer()
            .not_null()
            .auto_increment()
            .primary_key()
            .to_owned()
    };
    // MySQL 的 TEXT 只有 64 KiB，整行快照可能超出。
    let changes = if dialect.is_mysql_family() {
        "MEDIUMTEXT"
    } else {
        "TEXT"
    };
    let mut create = Table::create();
    create
        .table(TABLE)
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
        .name(SUBJECT_INDEX)
        .table(TABLE)
        .col("kind")
        .col("subject")
        .col("tenant_id")
        .col("subject_id")
        .col("created_at");
    // 四个文本列在 utf8mb4 下合计 2360 字节，低于 InnoDB 索引键的 3072 字节上限。
    // MySQL 与 TiDB 没有 CREATE INDEX IF NOT EXISTS，索引随建表语句一起写，表已存在时整条跳过。
    if dialect.is_mysql_family() {
        create
            .index(&mut index)
            .engine("InnoDB")
            .character_set("utf8mb4")
            .collate("utf8mb4_bin");
        db.execute(&create).await?;
        return Ok(());
    }
    db.execute(&create).await?;
    db.execute(index.if_not_exists()).await?;
    Ok(())
}

pub(crate) async fn drop_table(db: &impl ConnectionTrait) -> Result<(), DbErr> {
    db.execute(Table::drop().table(TABLE).if_exists()).await?;
    Ok(())
}
