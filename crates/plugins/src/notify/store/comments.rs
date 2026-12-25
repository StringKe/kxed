//! 通知站内信、outbox 与死信表在 MySQL / TiDB 上的中文表、列与索引注释。

use super::NotifyTables;
use super::schema::create_statements;
use crate::notify::{MAX_RECIPIENT_ID_BYTES, MAX_RECIPIENT_KIND_BYTES};
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};

pub(super) const NOTIFICATIONS_TABLE_COMMENT: &str = "站内信：每个收件人一条通知记录与已读状态";
pub(super) const OUTBOX_TABLE_COMMENT: &str = "通知投递 outbox：待投递的通道消息与领取租约";
pub(super) const DEAD_LETTER_TABLE_COMMENT: &str = "通知死信：重试耗尽或不可投递的消息";

pub(super) const INBOX_INDEX_COMMENT: &str = "按收件人分页读取站内信";
pub(super) const UNREAD_INDEX_COMMENT: &str = "按收件人统计与读取未读站内信";
pub(super) const CREATED_INDEX_COMMENT: &str = "按创建时间清理与扫描站内信";
pub(super) const CLAIM_INDEX_COMMENT: &str = "按主键顺序领取待投递 outbox 并跳过未到期租约";
pub(super) const OWNER_INDEX_COMMENT: &str = "按实例查询已领取的 outbox";
pub(super) const CHANNEL_INDEX_COMMENT: &str = "按通道与创建时间统计积压";
pub(super) const DEAD_CHANNEL_INDEX_COMMENT: &str = "按通道查看死信";
pub(super) const FAILED_INDEX_COMMENT: &str = "按失败时间清理死信";

fn col(name: &'static str, definition: String, comment: &'static str) -> CommentedColumn {
    CommentedColumn {
        name,
        definition,
        comment,
    }
}

fn recipient_columns() -> Vec<CommentedColumn> {
    vec![
        col(
            "recipient_kind",
            format!("VARCHAR({MAX_RECIPIENT_KIND_BYTES}) NOT NULL"),
            "收件人类型（如 user、email）",
        ),
        col(
            "recipient_id",
            format!("VARCHAR({MAX_RECIPIENT_ID_BYTES}) NOT NULL"),
            "收件人标识",
        ),
    ]
}

fn message_columns() -> Vec<CommentedColumn> {
    vec![
        col("name", "VARCHAR(128) NOT NULL".into(), "通知模板名称"),
        col("body", "TEXT NOT NULL".into(), "通知正文"),
    ]
}

/// 为已存在的 MySQL / TiDB 通知表补齐表、列与索引注释；其余方言直接返回。
pub(super) async fn ensure_comments(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &NotifyTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let indexes = tables.indexes(dialect);
    let commented = |index: &crate::seaorm::sql::indexes::Index<'_>| CommentedIndex {
        name: index.name.clone(),
        unique: index.unique,
        columns: index.columns,
        comment: index.comment.unwrap_or_default(),
    };
    let mut notifications = vec![col(
        "id",
        "VARCHAR(32) NOT NULL".into(),
        "通知 ID（雪花编号字符串）",
    )];
    notifications.extend(recipient_columns());
    notifications.extend(message_columns());
    notifications.extend([
        col(
            "read_at",
            "BIGINT NULL".into(),
            "已读时刻，Unix 毫秒 UTC，NULL 表示未读",
        ),
        col(
            "created_at",
            "BIGINT NOT NULL".into(),
            "创建时刻，Unix 毫秒 UTC",
        ),
    ]);
    let mut outbox = vec![
        col("id", "BIGINT NOT NULL".into(), "待投递记录 ID（雪花编号）"),
        col(
            "notification_id",
            "VARCHAR(32) NOT NULL".into(),
            "关联的通知 ID",
        ),
        col("channel", "VARCHAR(32) NOT NULL".into(), "投递通道名称"),
    ];
    outbox.extend(recipient_columns());
    outbox.extend(message_columns());
    outbox.extend([
        col(
            "created_at",
            "BIGINT NOT NULL".into(),
            "创建时刻，Unix 毫秒 UTC",
        ),
        col(
            "lease_owner",
            "VARCHAR(96) NULL".into(),
            "当前领取投递的实例标识",
        ),
        col(
            "lease_until",
            "BIGINT NOT NULL DEFAULT 0".into(),
            "领取租约到期时刻，Unix 毫秒 UTC",
        ),
        col(
            "attempts",
            "INT NOT NULL DEFAULT 0".into(),
            "已尝试投递次数",
        ),
        col("last_error", "VARCHAR(512) NULL".into(), "最近一次投递错误"),
    ]);
    let mut dead_letter = vec![
        col("id", "BIGINT NOT NULL".into(), "死信记录 ID（雪花编号）"),
        col("outbox_id", "BIGINT NOT NULL".into(), "原 outbox 记录 ID"),
        col(
            "notification_id",
            "VARCHAR(32) NOT NULL".into(),
            "关联的通知 ID",
        ),
        col("channel", "VARCHAR(32) NOT NULL".into(), "投递通道名称"),
    ];
    dead_letter.extend(recipient_columns());
    dead_letter.extend(message_columns());
    dead_letter.extend([
        col("reason", "VARCHAR(512) NOT NULL".into(), "进入死信的原因"),
        col("attempts", "INT NOT NULL".into(), "最终投递尝试次数"),
        col(
            "failed_at",
            "BIGINT NOT NULL".into(),
            "最终失败时刻，Unix 毫秒 UTC",
        ),
    ]);
    let specs = [
        TableComments {
            table: &tables.notifications,
            comment: NOTIFICATIONS_TABLE_COMMENT,
            columns: notifications,
            indexes: vec![
                commented(&indexes[1]),
                commented(&indexes[0]),
                commented(&indexes[2]),
            ],
        },
        TableComments {
            table: &tables.outbox,
            comment: OUTBOX_TABLE_COMMENT,
            columns: outbox,
            indexes: vec![
                commented(&indexes[3]),
                commented(&indexes[4]),
                commented(&indexes[5]),
            ],
        },
        TableComments {
            table: &tables.dead_letter,
            comment: DEAD_LETTER_TABLE_COMMENT,
            columns: dead_letter,
            indexes: vec![commented(&indexes[6]), commented(&indexes[7])],
        },
    ];
    for spec in &specs {
        comments::ensure(db, dialect, spec).await?;
    }
    Ok(())
}

/// 通知三表的建表语句（含内联注释）与索引注释补齐，供迁移和存量升级共用。
pub(super) async fn ensure_tables(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &NotifyTables,
) -> Result<(), DbErr> {
    crate::seaorm::sql::execute_statements(db, &create_statements(dialect, tables)).await?;
    crate::seaorm::sql::indexes::repair(db, &tables.indexes(dialect)).await?;
    ensure_comments(db, dialect, tables).await
}

pub(super) struct NotifyCommentsMigration {
    pub(super) tables: NotifyTables,
    pub(super) migration_name: String,
}

impl crate::seaorm::sea_orm_migration::MigrationName for NotifyCommentsMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[crate::seaorm::sea_orm_migration::async_trait::async_trait]
impl crate::seaorm::sea_orm_migration::MigrationTrait for NotifyCommentsMigration {
    async fn up(
        &self,
        manager: &crate::seaorm::sea_orm_migration::SchemaManager,
    ) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        ensure_comments(db, dialect, &self.tables).await
    }

    async fn down(
        &self,
        _manager: &crate::seaorm::sea_orm_migration::SchemaManager,
    ) -> Result<(), DbErr> {
        Ok(())
    }
}
