//! Webhook outbox 与入站去重表在 MySQL / TiDB 上的中文表、列与索引注释。

use super::tables::WebhookTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};
use crate::seaorm::SqlDialect;

pub(super) const OUTBOX_TABLE_COMMENT: &str =
    "Webhook outbox：待投递的出站 Webhook 记录、重试状态与租约";
pub(super) const OUTBOX_DUE_INDEX_COMMENT: &str = "按状态与下次尝试时刻领取到期投递";
pub(super) const OUTBOX_OWNER_INDEX_COMMENT: &str = "按实例查询已领取的投递";
pub(super) const DEDUPE_TABLE_COMMENT: &str =
    "Webhook 入站去重：按范围与事件 ID 记录已收到的入站事件";
pub(super) const DEDUPE_EXPIRES_INDEX_COMMENT: &str = "按过期时刻清理入站去重记录";

fn col(name: &'static str, definition: &str, comment: &'static str) -> CommentedColumn {
    CommentedColumn {
        name,
        definition: definition.into(),
        comment,
    }
}

/// 为已存在的 MySQL / TiDB Webhook outbox 表补齐表、列与索引注释；其余方言直接返回。
pub(super) async fn ensure_outbox_comments(
    connection: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &WebhookTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let spec = TableComments {
        table: &tables.outbox,
        comment: OUTBOX_TABLE_COMMENT,
        columns: vec![
            col("id", "VARCHAR(128) NOT NULL", "投递记录 ID，主键"),
            col("url", "VARCHAR(2048) NOT NULL", "目标回调地址"),
            col("event_type", "VARCHAR(255) NOT NULL", "事件类型"),
            col("payload", "MEDIUMBLOB NOT NULL", "请求体原始字节"),
            col("headers_masked", "TEXT NOT NULL", "脱敏后的请求头 JSON"),
            col(
                "status",
                "VARCHAR(32) NOT NULL",
                "投递状态 pending/delivered/dead_letter",
            ),
            col("attempts", "INT NOT NULL DEFAULT 0", "已尝试投递次数"),
            col(
                "next_attempt_at_ms",
                "BIGINT NOT NULL",
                "下次可尝试投递时刻，Unix 毫秒 UTC",
            ),
            col("lease_owner", "VARCHAR(128) NULL", "当前领取投递的实例标识"),
            col(
                "lease_until_ms",
                "BIGINT NULL",
                "领取租约到期时刻，Unix 毫秒 UTC",
            ),
            col("last_status_code", "INT NULL", "最近一次响应 HTTP 状态码"),
            col("last_error", "TEXT NULL", "最近一次投递错误"),
            col(
                "attempt_history",
                "MEDIUMTEXT NOT NULL",
                "投递尝试历史 JSON",
            ),
            col(
                "created_at_ms",
                "BIGINT NOT NULL",
                "创建时刻，Unix 毫秒 UTC",
            ),
            col(
                "updated_at_ms",
                "BIGINT NOT NULL",
                "最近更新时刻，Unix 毫秒 UTC",
            ),
            col("request_id", "VARCHAR(128) NULL", "关联请求 ID，用于排查"),
            col(
                "traceparent",
                "VARCHAR(128) NULL",
                "W3C Trace Context 链路标识",
            ),
            col(
                "partition_key",
                "VARCHAR(128) NULL",
                "分区键，按业务分区保序投递",
            ),
        ],
        indexes: vec![
            CommentedIndex {
                name: tables.due_index(),
                unique: false,
                columns: "status, next_attempt_at_ms, created_at_ms, lease_until_ms",
                comment: OUTBOX_DUE_INDEX_COMMENT,
            },
            CommentedIndex {
                name: tables.owner_index(),
                unique: false,
                columns: "lease_owner",
                comment: OUTBOX_OWNER_INDEX_COMMENT,
            },
        ],
    };
    comments::ensure(connection, dialect, &spec).await
}

/// 为已存在的 MySQL / TiDB 入站去重表补齐表、列与索引注释；其余方言直接返回。
pub(super) async fn ensure_dedupe_comments(
    connection: &impl ConnectionTrait,
    dialect: SqlDialect,
    table: &str,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let spec = TableComments {
        table,
        comment: DEDUPE_TABLE_COMMENT,
        columns: vec![
            col(
                "scope",
                "VARCHAR(128) NOT NULL",
                "去重范围，区分不同来源或接入点",
            ),
            col("event_id", "VARCHAR(191) NOT NULL", "外部事件 ID"),
            col(
                "received_at_ms",
                "BIGINT NOT NULL",
                "首次接收时刻，Unix 毫秒 UTC",
            ),
            col(
                "expires_at_ms",
                "BIGINT NOT NULL",
                "去重记录过期时刻，Unix 毫秒 UTC",
            ),
        ],
        indexes: vec![CommentedIndex {
            name: kxed_core::database::derived_index_name(table, "expires"),
            unique: false,
            columns: "expires_at_ms",
            comment: DEDUPE_EXPIRES_INDEX_COMMENT,
        }],
    };
    comments::ensure(connection, dialect, &spec).await
}
