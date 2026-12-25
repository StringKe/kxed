use super::{RangeBound, TiDbTableOptions};
use kxed_core::audit::SqlDialect;
use sea_orm::DbErr;
use sea_orm::sea_query::{
    ColumnDef, IndexCreateStatement, MysqlQueryBuilder, PostgresQueryBuilder, SqliteQueryBuilder,
    TableCreateStatement,
};

impl TiDbTableOptions {
    /// 渲染指定方言下的表尾缀 SQL 片段（不含前导空格；SQLite / PostgreSQL 返回空串）。
    pub fn render_suffix(&self, dialect: SqlDialect) -> Result<String, DbErr> {
        self.validate()?;
        if !dialect.is_mysql_family() {
            return Ok(String::new());
        }
        let mut parts = Vec::new();
        if self.charset_utf8mb4 {
            parts.push(format!(
                "ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE={}",
                self.collate
            ));
        }
        if dialect == SqlDialect::TiDb {
            if let Some(bits) = self.shard_row_id_bits {
                parts.push(format!("SHARD_ROW_ID_BITS = {bits}"));
            }
            if let Some(bits) = self.pre_split_regions {
                parts.push(format!("PRE_SPLIT_REGIONS = {bits}"));
            }
            if let Some(ttl) = &self.ttl {
                let enable = if ttl.enabled { "ON" } else { "OFF" };
                parts.push(format!(
                    "/*T![ttl] TTL = `{}` + INTERVAL {} */ /*T![ttl] TTL_ENABLE = '{enable}' */",
                    ttl.column,
                    ttl.expire_interval.trim()
                ));
            }
        }
        if let Some(comment) = &self.table_comment {
            parts.push(format!("COMMENT = '{}'", escape_sql_string(comment)));
        }
        if let Some(spec) = &self.range_partition {
            let defs: Vec<String> = spec
                .partitions
                .iter()
                .map(|p| match &p.bound {
                    RangeBound::LessThan(expr) => {
                        format!("PARTITION `{}` VALUES LESS THAN ({})", p.name, expr.trim())
                    }
                    RangeBound::MaxValue => {
                        format!("PARTITION `{}` VALUES LESS THAN MAXVALUE", p.name)
                    }
                })
                .collect();
            parts.push(format!(
                "PARTITION BY RANGE ({}) ({})",
                spec.expr.trim(),
                defs.join(", ")
            ));
        }
        Ok(parts.join(" "))
    }
}

/// 按目标方言渲染带 [`TiDbTableOptions`] 的完整 `CREATE TABLE` SQL。
pub fn render_create_table(
    stmt: &TableCreateStatement,
    dialect: SqlDialect,
    options: &TiDbTableOptions,
) -> Result<String, DbErr> {
    options.validate()?;
    let mut sql = match dialect {
        SqlDialect::Sqlite => stmt.to_string(SqliteQueryBuilder),
        SqlDialect::Postgres => stmt.to_string(PostgresQueryBuilder),
        SqlDialect::MySql | SqlDialect::TiDb => stmt.to_string(MysqlQueryBuilder),
    };
    if dialect == SqlDialect::TiDb && options.nonclustered_pk {
        sql = inject_nonclustered_pk(sql)?;
    }
    let suffix = options.render_suffix(dialect)?;
    if !suffix.is_empty() {
        sql.push(' ');
        sql.push_str(&suffix);
    }
    Ok(sql)
}

/// 按目标方言渲染独立的 `CREATE INDEX`；`comment` 只在 MySQL / TiDB 写成索引选项 `COMMENT '...'`，SQLite / PostgreSQL 忽略。
/// sea-query 的 `IndexCreateStatement` 没有注释字段，所以注释由这里追加在列清单和 `USING` 之后。
pub fn render_create_index(
    stmt: &IndexCreateStatement,
    dialect: SqlDialect,
    comment: Option<&str>,
) -> Result<String, DbErr> {
    let mut sql = match dialect {
        SqlDialect::Sqlite => stmt.to_string(SqliteQueryBuilder),
        SqlDialect::Postgres => stmt.to_string(PostgresQueryBuilder),
        SqlDialect::MySql | SqlDialect::TiDb => stmt.to_string(MysqlQueryBuilder),
    };
    if let Some(comment) = comment.filter(|_| dialect.is_mysql_family()) {
        if comment.contains('\0') {
            return Err(DbErr::Custom(
                "index comment must not contain NUL bytes".to_owned(),
            ));
        }
        sql.push_str(&format!(" COMMENT '{}'", escape_sql_string(comment)));
    }
    Ok(sql)
}

/// 跨方言列注释扩展：仅在 MySQL / TiDB 写入 `COMMENT`，在 SQLite / PostgreSQL 自动忽略，
/// 避免 SQLite 建表触发语法错误。
pub trait ColumnCommentExt {
    fn comment_for_dialect(&mut self, dialect: SqlDialect, text: &str) -> &mut Self;
}

impl ColumnCommentExt for ColumnDef {
    fn comment_for_dialect(&mut self, dialect: SqlDialect, text: &str) -> &mut Self {
        if dialect.is_mysql_family() {
            self.comment(text);
        }
        self
    }
}

fn inject_nonclustered_pk(sql: String) -> Result<String, DbErr> {
    const MARKER: &str = "/*T![clustered_index] NONCLUSTERED */";
    if sql.contains(MARKER) {
        return Ok(sql);
    }
    // 优先匹配表级 `PRIMARY KEY (...)`
    if let Some(pos) = sql.find("PRIMARY KEY (") {
        let after = &sql[pos + "PRIMARY KEY (".len()..];
        if let Some(close_rel) = after.find(')') {
            let insert_at = pos + "PRIMARY KEY (".len() + close_rel + 1;
            let mut out = String::with_capacity(sql.len() + MARKER.len() + 1);
            out.push_str(&sql[..insert_at]);
            out.push(' ');
            out.push_str(MARKER);
            out.push_str(&sql[insert_at..]);
            return Ok(out);
        }
    }
    // 其次匹配列级 `PRIMARY KEY`
    if let Some(pos) = sql.find("PRIMARY KEY") {
        let insert_at = pos + "PRIMARY KEY".len();
        let mut out = String::with_capacity(sql.len() + MARKER.len() + 1);
        out.push_str(&sql[..insert_at]);
        out.push(' ');
        out.push_str(MARKER);
        out.push_str(&sql[insert_at..]);
        return Ok(out);
    }
    Err(DbErr::Custom(
        "with_nonclustered_pk() requires a PRIMARY KEY clause in TableCreateStatement".to_owned(),
    ))
}

pub(super) fn validate_ttl_interval(raw: &str) -> Result<(), DbErr> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split_whitespace();
    let Some(amount) = parts.next() else {
        return Err(DbErr::Custom(
            "TiDB TTL interval must not be empty".to_owned(),
        ));
    };
    let Some(unit) = parts.next() else {
        return Err(DbErr::Custom(format!(
            "TiDB TTL interval must be '<number> <UNIT>' (e.g. '180 DAY'), got {raw:?}"
        )));
    };
    if parts.next().is_some() {
        return Err(DbErr::Custom(format!(
            "TiDB TTL interval has unexpected trailing tokens: {raw:?}"
        )));
    }
    let count: u64 = amount.parse().map_err(|_| {
        DbErr::Custom(format!(
            "TiDB TTL interval amount must be a positive integer, got {amount:?}"
        ))
    })?;
    if count == 0 {
        return Err(DbErr::Custom(
            "TiDB TTL interval amount must be greater than zero".to_owned(),
        ));
    }
    let valid_unit = matches!(
        unit.to_ascii_uppercase().as_str(),
        "SECOND" | "MINUTE" | "HOUR" | "DAY" | "WEEK" | "MONTH" | "QUARTER" | "YEAR"
    );
    if !valid_unit {
        return Err(DbErr::Custom(format!(
            "unsupported TiDB TTL interval unit {unit:?}; expected SECOND/MINUTE/HOUR/DAY/WEEK/MONTH/QUARTER/YEAR"
        )));
    }
    Ok(())
}

pub(super) fn validate_sql_expr(expr: &str, label: &str) -> Result<(), DbErr> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Err(DbErr::Custom(format!("{label} must not be empty")));
    }
    if trimmed.contains(';')
        || trimmed.contains("--")
        || trimmed.contains("/*")
        || trimmed.contains("*/")
        || trimmed.chars().any(char::is_control)
    {
        return Err(DbErr::Custom(format!(
            "{label} contains forbidden SQL characters: {expr:?}"
        )));
    }
    Ok(())
}

fn escape_sql_string(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('\'', "''")
}
