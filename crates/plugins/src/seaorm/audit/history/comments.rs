//! 审计日志表在 MySQL / TiDB 上的中文表、列与索引注释，以及存量表的注释补齐。

use super::AuditTables;
use crate::seaorm::SqlDialect;
use crate::seaorm::sql::comments::{
    self, CommentedColumn, CommentedIndex, TableComments, column_comment, table_comment,
};
use sea_orm::{ConnectionTrait, DbErr};

const TABLE_COMMENT: &str = "审计日志：只追加的业务变更历史，每行记录一次实体或认证相关操作";
const SUBJECT_INDEX_COMMENT: &str = "按对象类型、主体与租户查询该对象的审计记录";
pub(super) const CREATED_AT_ID_INDEX_COMMENT: &str = "按创建时间倒序分页查询审计日志";
pub(super) const ACTOR_CREATED_AT_ID_INDEX_COMMENT: &str = "按操作人倒序分页查询其操作记录";

fn columns() -> Vec<(&'static str, String, &'static str)> {
    vec![
        (
            "id",
            "BIGINT NOT NULL".into(),
            "雪花主键，审计日志记录内部身份",
        ),
        (
            "kind",
            "VARCHAR(16) NOT NULL".into(),
            "审计对象类型，取 entity 实体变更 / auth 认证事件 / record 业务记录",
        ),
        (
            "subject",
            "VARCHAR(64) NOT NULL".into(),
            "审计对象所属主体类型",
        ),
        ("subject_id", "VARCHAR(255) NOT NULL".into(), "审计对象标识"),
        (
            "tenant_id",
            "VARCHAR(255) NOT NULL".into(),
            "审计对象所属租户标识",
        ),
        (
            "action",
            "VARCHAR(32) NOT NULL".into(),
            "操作类型，如 create / update / delete / restore",
        ),
        ("changes", "MEDIUMTEXT NOT NULL".into(), "变更前后快照 JSON"),
        ("actor_type", "VARCHAR(64) NOT NULL".into(), "操作人类型"),
        ("actor_id", "VARCHAR(255) NOT NULL".into(), "操作人标识"),
        (
            "created_at",
            "DATETIME(6) NOT NULL".into(),
            "操作发生时刻，UTC",
        ),
    ]
}

/// MySQL / TiDB 建表语句：表、列与三个查询索引都带中文注释。
pub(crate) fn create_statement(dialect: SqlDialect, tables: &AuditTables) -> String {
    let table = &tables.audit_log;
    let bodies = columns()
        .into_iter()
        .map(|(name, definition, comment)| {
            let key = if name == "id" { " PRIMARY KEY" } else { "" };
            format!(
                "{name} {definition}{key}{}",
                column_comment(dialect, comment)
            )
        })
        .chain([
            format!(
                "INDEX {} (kind, subject, tenant_id, subject_id, created_at){}",
                tables.subject_index(),
                column_comment(dialect, SUBJECT_INDEX_COMMENT)
            ),
            format!(
                "INDEX {} (created_at, id){}",
                tables.created_at_id_index(),
                column_comment(dialect, CREATED_AT_ID_INDEX_COMMENT)
            ),
            format!(
                "INDEX {} (actor_id, created_at, id){}",
                tables.actor_created_at_id_index(),
                column_comment(dialect, ACTOR_CREATED_AT_ID_INDEX_COMMENT)
            ),
        ])
        .collect::<Vec<_>>()
        .join(",\n    ");
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (\n    {bodies}\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin{}",
        table_comment(dialect, TABLE_COMMENT)
    )
}

/// 对齐存量审计日志表的 MySQL / TiDB 表与列注释，并仅在索引缺失时补建带注释的索引；注释已对齐时不发 DDL。
pub(crate) async fn ensure(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let columns = columns()
        .into_iter()
        .map(|(name, definition, comment)| CommentedColumn {
            name,
            definition,
            comment,
        })
        .collect();
    let spec = TableComments {
        table: &tables.audit_log,
        comment: TABLE_COMMENT,
        columns,
        indexes: vec![
            CommentedIndex {
                name: tables.subject_index(),
                unique: false,
                columns: "kind, subject, tenant_id, subject_id, created_at",
                comment: SUBJECT_INDEX_COMMENT,
            },
            CommentedIndex {
                name: tables.created_at_id_index(),
                unique: false,
                columns: "created_at, id",
                comment: CREATED_AT_ID_INDEX_COMMENT,
            },
            CommentedIndex {
                name: tables.actor_created_at_id_index(),
                unique: false,
                columns: "actor_id, created_at, id",
                comment: ACTOR_CREATED_AT_ID_INDEX_COMMENT,
            },
        ],
    };
    comments::ensure(db, dialect, &spec).await
}
