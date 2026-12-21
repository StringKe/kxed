//! 存量旧表元数据探测与主体 ID 映射辅助（支持 SQLite / PostgreSQL / MySQL / TiDB）。

use crate::identity::error::IdentityError;
use crate::seaorm::sql::statement;
use crate::seaorm::{ErrorCause, SqlDialect};
use sea_orm::{ConnectionTrait, DbErr, QueryResult};
use std::collections::HashSet;

pub(super) fn map_err(err: DbErr) -> IdentityError {
    IdentityError::AuthenticationUnavailable(ErrorCause::of(&err).summary())
}

/// 查询指定表的所有列名（统一转 ASCII 小写）；表不存在时返回空集合。
pub(super) async fn table_columns(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    table: &str,
) -> Result<HashSet<String>, IdentityError> {
    let backend = conn.get_database_backend();
    let sql = match dialect {
        SqlDialect::Sqlite => "SELECT name FROM pragma_table_info(?, 'main')",
        SqlDialect::Postgres => {
            "SELECT column_name FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = lower(?)"
        }
        SqlDialect::MySql | SqlDialect::TiDb => {
            "SELECT COLUMN_NAME FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?"
        }
    };
    let rows = conn
        .query_all_raw(statement(backend, sql, vec![table.into()]))
        .await
        .map_err(map_err)?;
    let mut cols = HashSet::with_capacity(rows.len());
    for row in rows {
        let name: String = row.try_get_by_index(0).map_err(map_err)?;
        cols.insert(name.to_ascii_lowercase());
    }
    Ok(cols)
}

/// 判断目标物理表是否已存在。
pub(super) async fn is_table_present(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    table: &str,
) -> Result<bool, IdentityError> {
    Ok(!table_columns(conn, dialect, table).await?.is_empty())
}

/// 统计指定表总行数（用于 `dry_run` 预检报告）。
pub(super) async fn count_rows(
    conn: &impl ConnectionTrait,
    table: &str,
) -> Result<u64, IdentityError> {
    let backend = conn.get_database_backend();
    let row = conn
        .query_one_raw(statement(
            backend,
            &format!("SELECT COUNT(*) FROM {table}"),
            vec![],
        ))
        .await
        .map_err(map_err)?;
    let count: i64 = match row {
        Some(r) => r.try_get_by_index(0).map_err(map_err)?,
        None => 0,
    };
    Ok(u64::try_from(count).unwrap_or(0))
}

/// 将旧表 `subject` 字符串解析为主体 `i64` 主键（优先直接解析正整数，否则按 `public_id` 反查 `<p>_users`）。
pub(super) async fn resolve_user_id(
    conn: &impl ConnectionTrait,
    users_table: &str,
    subject: &str,
) -> Result<Option<i64>, IdentityError> {
    let trimmed = subject.trim();
    if let Ok(id) = trimmed.parse::<i64>() {
        if id > 0 {
            return Ok(Some(id));
        }
    }
    let backend = conn.get_database_backend();
    let sql = format!("SELECT id FROM {users_table} WHERE public_id = ? LIMIT 1");
    let row = conn
        .query_one_raw(statement(backend, &sql, vec![trimmed.into()]))
        .await
        .map_err(map_err)?;
    match row {
        Some(r) => Ok(Some(r.try_get_by_index(0).map_err(map_err)?)),
        None => Ok(None),
    }
}

pub(super) fn row_bool(row: &QueryResult, col: &str) -> Result<bool, IdentityError> {
    if let Ok(v) = row.try_get::<bool>("", col) {
        return Ok(v);
    }
    if let Ok(v) = row.try_get::<i8>("", col) {
        return Ok(v != 0);
    }
    if let Ok(v) = row.try_get::<i16>("", col) {
        return Ok(v != 0);
    }
    if let Ok(v) = row.try_get::<i32>("", col) {
        return Ok(v != 0);
    }
    let v: i64 = row.try_get("", col).map_err(map_err)?;
    Ok(v != 0)
}
