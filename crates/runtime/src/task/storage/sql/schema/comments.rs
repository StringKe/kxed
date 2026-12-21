use crate::task::storage::sql::driver::Dialect;
use kxed_core::audit::SqlDialect;

/// 仅 MySQL / TiDB 生成列与索引的 `COMMENT '...'` 片段，单引号按 SQL 标准双写转义。
pub(in crate::task::storage::sql) fn inline_comment(dialect: SqlDialect, text: &str) -> String {
    if dialect.is_mysql_family() && !text.is_empty() {
        format!(" COMMENT '{}'", text.replace('\'', "''"))
    } else {
        String::new()
    }
}

/// 组合建表尾缀选项与表级中文注释（仅 MySQL / TiDB 附加 `COMMENT='...'`）。
pub(in crate::task::storage::sql) fn table_options(dialect: &Dialect, comment: &str) -> String {
    if dialect.audit.is_mysql_family() && !comment.is_empty() {
        format!(
            "{} COMMENT='{}'",
            dialect.table_options,
            comment.replace('\'', "''")
        )
    } else {
        dialect.table_options.to_owned()
    }
}
