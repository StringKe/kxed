//! 跨方言建表公共原语与 [`IdentitySchemaOptions`] 定义。

use crate::identity::config::IdentityConfig;
use crate::seaorm::sql::comments::escape;
use crate::seaorm::SqlDialect;

/// MySQL / TiDB 身份底座表级选项（默认 `utf8mb4_unicode_ci`，敏感查重列单独指定 `utf8mb4_bin` / `ascii_bin`）。
pub(crate) const MYSQL_IDENTITY_TABLE_OPTIONS: &str =
    " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci";

/// 索引定义元组：`(is_unique, index_name, columns, chinese_comment)`。
pub(crate) type IndexSpec = (bool, String, &'static str, &'static str);

/// 身份底座建表与迁移可选扩展表开关。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentitySchemaOptions {
    pub enable_auth_events_table: bool,
    pub enable_merges_table: bool,
    pub enable_tenancy_tables: bool,
    pub auth_events_tidb_ttl_days: Option<u32>,
}

impl Default for IdentitySchemaOptions {
    fn default() -> Self {
        Self {
            enable_auth_events_table: true,
            enable_merges_table: false,
            enable_tenancy_tables: false,
            auth_events_tidb_ttl_days: None,
        }
    }
}

impl IdentitySchemaOptions {
    /// 从 [`IdentityConfig`] 提取建表选项。
    pub fn from_config(config: &IdentityConfig) -> Self {
        Self {
            enable_auth_events_table: config.enable_auth_events_table,
            enable_merges_table: config.enable_merges_table,
            enable_tenancy_tables: config.enable_tenancy_tables,
            auth_events_tidb_ttl_days: config.auth_events_tidb_ttl_days,
        }
    }

    /// 仅启用四张核心表。
    pub fn core_only() -> Self {
        Self {
            enable_auth_events_table: false,
            enable_merges_table: false,
            enable_tenancy_tables: false,
            auth_events_tidb_ttl_days: None,
        }
    }

    /// 启用全部四核心表与五可选表（适用于完整多租户与合并审计部署）。
    pub fn all() -> Self {
        Self {
            enable_auth_events_table: true,
            enable_merges_table: true,
            enable_tenancy_tables: true,
            auth_events_tidb_ttl_days: None,
        }
    }

    /// 为 TiDB 下的 `<p>_user_auth_events` 表开启原生行级 TTL 自动清理天数。
    pub fn with_auth_events_tidb_ttl_days(mut self, days: u32) -> Self {
        self.auth_events_tidb_ttl_days = (days > 0).then_some(days);
        self
    }
}

pub(crate) fn ts_type(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::MySql | SqlDialect::TiDb => "DATETIME(6)",
        SqlDialect::Postgres => "TIMESTAMPTZ(6)",
        SqlDialect::Sqlite => "TEXT",
    }
}

pub(crate) fn bool_def(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::MySql | SqlDialect::TiDb => "TINYINT(1) NOT NULL DEFAULT 0",
        SqlDialect::Postgres => "BOOLEAN NOT NULL DEFAULT FALSE",
        SqlDialect::Sqlite => "INTEGER NOT NULL DEFAULT 0",
    }
}

pub(crate) fn utf8_bin(dialect: SqlDialect) -> &'static str {
    if dialect.is_mysql_family() {
        " CHARACTER SET utf8mb4 COLLATE utf8mb4_bin"
    } else {
        ""
    }
}

pub(crate) fn ascii_bin(dialect: SqlDialect) -> &'static str {
    if dialect.is_mysql_family() {
        " CHARACTER SET ascii COLLATE ascii_bin"
    } else {
        ""
    }
}

pub(crate) fn col_comment(dialect: SqlDialect, text: &str) -> String {
    if dialect.is_mysql_family() {
        format!(" COMMENT '{}'", escape(text))
    } else {
        String::new()
    }
}

/// 生成 9 列标准审计字段 DDL（全部带中文 COMMENT）。
pub(crate) fn audit_cols_ddl(dialect: SqlDialect) -> String {
    let ts = ts_type(dialect);
    let c = |text: &str| col_comment(dialect, text);
    format!(
        "created_at {ts} NOT NULL{}, \
         created_by_id BIGINT NULL{}, \
         created_by_type VARCHAR(32) NULL{}, \
         updated_at {ts} NOT NULL{}, \
         updated_by_id BIGINT NULL{}, \
         updated_by_type VARCHAR(32) NULL{}, \
         deleted_at {ts} NULL{}, \
         deleted_by_id BIGINT NULL{}, \
         deleted_by_type VARCHAR(32) NULL{}",
        c("创建时间（UTC）"),
        c("创建人主体 ID，系统任务为空"),
        c("创建人主体类型（employee/end_user/app）"),
        c("更新时间（UTC）"),
        c("最后更新人主体 ID，系统任务为空"),
        c("最后更新人主体类型（employee/end_user/app）"),
        c("软删除时间（UTC），为空表示未删除"),
        c("删除人主体 ID，系统任务为空"),
        c("删除人主体类型（employee/end_user/app）"),
    )
}

/// 按方言拼接 `CREATE TABLE IF NOT EXISTS` 与索引 DDL（MySQL/TiDB 内联带 COMMENT，PG/SQLite 独立建索引）。
pub(crate) fn push_table(
    stmts: &mut Vec<String>,
    dialect: SqlDialect,
    table: &str,
    table_comment: &str,
    columns_sql: &str,
    indexes: &[IndexSpec],
    extra_suffix: &str,
) {
    let mysql = dialect.is_mysql_family();
    let mut inline = String::new();
    if mysql {
        for (unique, name, cols, comment) in indexes {
            let kind = if *unique { "UNIQUE INDEX" } else { "INDEX" };
            inline.push_str(&format!(
                ", {kind} {name} ({cols}) COMMENT '{}'",
                escape(comment)
            ));
        }
    }
    let suffix = if mysql {
        format!(
            "{MYSQL_IDENTITY_TABLE_OPTIONS} COMMENT='{}'{extra_suffix}",
            escape(table_comment)
        )
    } else {
        String::new()
    };
    stmts.push(format!(
        "CREATE TABLE IF NOT EXISTS {table} ({columns_sql}{inline}){suffix}"
    ));
    if !mysql {
        for (unique, name, cols, _) in indexes {
            let kind = if *unique { "UNIQUE INDEX" } else { "INDEX" };
            stmts.push(format!(
                "CREATE {kind} IF NOT EXISTS {name} ON {table} ({cols})"
            ));
        }
    }
}
