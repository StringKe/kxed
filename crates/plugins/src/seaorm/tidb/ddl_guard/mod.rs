//! 存量数据库安全 DDL 守卫：幂等探测/删除索引、建唯一键前查重返回样例、按实际列顺序与唯一性核验并带注释重建索引。

use super::TiDbMigrationTarget;
use crate::seaorm::connection::dialect::detect;
use crate::seaorm::sql::schema_name;
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, DbErr, QueryResult, Statement, Value};

/// 默认建唯一键前查重返回的最大冲突样例数。
pub const DEFAULT_DUPLICATE_SAMPLE_LIMIT: usize = 5;

/// 校验 SQL 标识符（表名、索引名、列名），仅允许 `[A-Za-z0-9_]` 且非空，防止拼接 DDL 时引入注入。
fn validate_identifier(kind: &str, name: &str) -> Result<(), DbErr> {
    if name.is_empty()
        || name.len() > 128
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(DbErr::Custom(format!(
            "invalid SQL {kind} identifier `{name}`"
        )));
    }
    Ok(())
}

fn validate_columns(columns: &[&str]) -> Result<(), DbErr> {
    if columns.is_empty() {
        return Err(DbErr::Custom("index columns must not be empty".to_owned()));
    }
    for col in columns {
        validate_identifier("column", col)?;
    }
    Ok(())
}

fn quote_cols(columns: &[&str], quote: char) -> String {
    columns
        .iter()
        .map(|col| format!("{quote}{col}{quote}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// 跨方言判断 `table` 上是否存在名为 `index` 的索引（TiDB / MySQL / PostgreSQL / SQLite）。
pub async fn index_exists<T: TiDbMigrationTarget + ?Sized>(
    target: &T,
    table: &str,
    index: &str,
) -> Result<bool, DbErr> {
    validate_identifier("table", table)?;
    validate_identifier("index", index)?;
    let conn = target.tidb_connection();
    let dialect = detect(conn).await?;
    let backend = conn.get_database_backend();
    let stmt = match dialect {
        SqlDialect::MySql | SqlDialect::TiDb => Statement::from_sql_and_values(
            backend,
            "SELECT COUNT(*) AS cnt FROM information_schema.statistics \
             WHERE table_schema = DATABASE() AND table_name = ? AND index_name = ?",
            vec![Value::from(table), Value::from(index)],
        ),
        SqlDialect::Postgres => Statement::from_sql_and_values(
            backend,
            "SELECT COUNT(*) AS cnt FROM pg_catalog.pg_indexes \
             WHERE schemaname = current_schema() AND tablename = $1 AND indexname = $2",
            vec![Value::from(table), Value::from(index)],
        ),
        SqlDialect::Sqlite => Statement::from_sql_and_values(
            backend,
            "SELECT COUNT(*) AS cnt FROM main.sqlite_master \
             WHERE type = 'index' AND tbl_name = ? COLLATE NOCASE AND name = ? COLLATE NOCASE",
            vec![Value::from(table), Value::from(index)],
        ),
    };
    let Some(row) = conn.query_one_raw(stmt).await? else {
        return Ok(false);
    };
    let cnt: i64 = row.try_get("", "cnt")?;
    Ok(cnt > 0)
}

/// 跨方言幂等删除索引：若存在则删除并返回 `Ok(true)`，不存在直接返回 `Ok(false)`。
pub async fn drop_index_if_exists<T: TiDbMigrationTarget + ?Sized>(
    target: &T,
    table: &str,
    index: &str,
) -> Result<bool, DbErr> {
    if !index_exists(target, table, index).await? {
        return Ok(false);
    }
    let conn = target.tidb_connection();
    let dialect = detect(conn).await?;
    let sql = if dialect.is_mysql_family() {
        format!("ALTER TABLE `{table}` DROP INDEX `{index}`")
    } else {
        let schema = schema_name(conn).await?;
        format!("DROP INDEX IF EXISTS {schema}.\"{index}\"")
    };
    conn.execute_unprepared(&sql).await?;
    Ok(true)
}

/// 建唯一键前置查重：唯一键不约束含 `NULL` 的键值，仅检查全部列 `IS NOT NULL` 的存量重复组；
/// 发现重复时返回包含冲突组数与最多 `sample_limit` 条样例的错误，阻止后续改表。
pub async fn reject_duplicates<T: TiDbMigrationTarget + ?Sized>(
    target: &T,
    table: &str,
    index: &str,
    columns: &[&str],
    sample_limit: usize,
) -> Result<(), DbErr> {
    validate_identifier("table", table)?;
    validate_identifier("index", index)?;
    validate_columns(columns)?;

    let conn = target.tidb_connection();
    let dialect = detect(conn).await?;
    let quote = if dialect.is_mysql_family() { '`' } else { '"' };
    let physical = if dialect.is_mysql_family() {
        format!("`{table}`")
    } else {
        format!("{}.\"{table}\"", schema_name(conn).await?)
    };
    let group = quote_cols(columns, quote);
    let not_null = columns
        .iter()
        .map(|col| format!("{quote}{col}{quote} IS NOT NULL"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let count_sql = format!(
        "SELECT COUNT(*) AS cnt FROM (\
         SELECT 1 FROM {physical} WHERE {not_null} \
         GROUP BY {group} HAVING COUNT(*) > 1\
         ) AS dup_groups"
    );
    let backend = conn.get_database_backend();
    let groups: i64 = conn
        .query_one_raw(Statement::from_string(backend, count_sql))
        .await?
        .map(|row| row.try_get("", "cnt"))
        .transpose()?
        .unwrap_or(0);
    if groups == 0 {
        return Ok(());
    }

    let limit = sample_limit.clamp(1, 20);
    let select_cols = columns
        .iter()
        .enumerate()
        .map(|(i, col)| format!("CAST({quote}{col}{quote} AS CHAR) AS c{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let select_cols = if dialect.is_mysql_family() {
        select_cols
    } else {
        columns
            .iter()
            .enumerate()
            .map(|(i, col)| format!("CAST({quote}{col}{quote} AS TEXT) AS c{i}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let sample_sql = format!(
        "SELECT {select_cols}, COUNT(*) AS dup_cnt \
         FROM {physical} WHERE {not_null} \
         GROUP BY {group} HAVING COUNT(*) > 1 LIMIT {limit}"
    );
    let rows = conn
        .query_all_raw(Statement::from_string(backend, sample_sql))
        .await?;
    let samples: Vec<String> = rows
        .iter()
        .map(|row| format_duplicate_sample(row, columns.len()))
        .collect::<Result<_, _>>()?;
    Err(DbErr::Custom(format!(
        "迁移前置检查未通过，本迁移未改表：`{table}` 按 ({}) 有 {groups} 组重复，不能建唯一键 `{index}`；样例 {}",
        columns.join(", "),
        samples.join("; ")
    )))
}

fn format_duplicate_sample(row: &QueryResult, col_count: usize) -> Result<String, DbErr> {
    let mut parts = Vec::with_capacity(col_count);
    for idx in 0..col_count {
        let val: Option<String> = row.try_get("", &format!("c{idx}"))?;
        parts.push(val.unwrap_or_default());
    }
    let cnt: i64 = row.try_get("", "dup_cnt")?;
    Ok(format!("{} x{cnt}", parts.join("|")))
}

/// 组装 MySQL / TiDB 的 `ALTER TABLE ... ADD [UNIQUE] INDEX ... [COMMENT '...']` 语句（单引号双写转义）。
pub fn build_mysql_add_index_ddl(
    table: &str,
    index: &str,
    columns: &[&str],
    unique: bool,
    comment: Option<&str>,
) -> Result<String, DbErr> {
    validate_identifier("table", table)?;
    validate_identifier("index", index)?;
    validate_columns(columns)?;
    let kind = if unique { "UNIQUE INDEX" } else { "INDEX" };
    let comment_clause = comment
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| format!(" COMMENT '{}'", c.replace('\'', "''")))
        .unwrap_or_default();
    Ok(format!(
        "ALTER TABLE `{table}` ADD {kind} `{index}` ({}){comment_clause}",
        quote_cols(columns, '`')
    ))
}

/// 幂等确保 `table.index` 为给定列顺序与唯一性的索引（不带注释便捷入口）。
pub async fn ensure_index<T: TiDbMigrationTarget + ?Sized>(
    target: &T,
    table: &str,
    index: &str,
    columns: &[&str],
    unique: bool,
) -> Result<(), DbErr> {
    ensure_index_with_comment(target, table, index, columns, unique, None).await
}

/// 幂等确保 `table.index` 恰好是给定列顺序与唯一性的索引，并在 MySQL/TiDB 写入可选索引注释：
/// 已满足时直接跳过，建唯一键前必先执行 [`reject_duplicates`]，形状不符则先删后建并回查 `information_schema.statistics`。
pub async fn ensure_index_with_comment<T: TiDbMigrationTarget + ?Sized>(
    target: &T,
    table: &str,
    index: &str,
    columns: &[&str],
    unique: bool,
    comment: Option<&str>,
) -> Result<(), DbErr> {
    validate_identifier("table", table)?;
    validate_identifier("index", index)?;
    validate_columns(columns)?;

    let conn = target.tidb_connection();
    let dialect = detect(conn).await?;
    if !dialect.is_mysql_family() {
        if index_exists(target, table, index).await? {
            return Ok(());
        }
        if unique {
            reject_duplicates(
                target,
                table,
                index,
                columns,
                DEFAULT_DUPLICATE_SAMPLE_LIMIT,
            )
            .await?;
        }
        let kind = if unique { "UNIQUE INDEX" } else { "INDEX" };
        let schema = schema_name(conn).await?;
        let columns = quote_cols(columns, '"');
        let sql = if dialect == SqlDialect::Sqlite {
            format!("CREATE {kind} IF NOT EXISTS {schema}.\"{index}\" ON \"{table}\" ({columns})")
        } else {
            format!("CREATE {kind} IF NOT EXISTS \"{index}\" ON {schema}.\"{table}\" ({columns})")
        };
        conn.execute_unprepared(&sql).await?;
        if !index_exists(target, table, index).await? {
            return Err(DbErr::Custom(format!("索引 `{table}.{index}` 未建成")));
        }
        return Ok(());
    }

    let expected = columns.join(",");
    let current = mysql_index_shape(conn, table, index).await?;
    if let Some((actual, is_unique)) = &current {
        if *actual == expected && (*is_unique || !unique) {
            return Ok(());
        }
    }
    if unique {
        reject_duplicates(
            target,
            table,
            index,
            columns,
            DEFAULT_DUPLICATE_SAMPLE_LIMIT,
        )
        .await?;
    }
    if current.is_some() {
        conn.execute_unprepared(&format!("ALTER TABLE `{table}` DROP INDEX `{index}`"))
            .await?;
    }
    let ddl = build_mysql_add_index_ddl(table, index, columns, unique, comment)?;
    conn.execute_unprepared(&ddl).await?;

    match mysql_index_shape(conn, table, index).await? {
        Some((actual, is_unique)) if actual == expected && is_unique == unique => Ok(()),
        other => Err(DbErr::Custom(format!(
            "索引 `{table}.{index}` 重建后仍不符：期望 ({expected}, unique={unique})，实际 {other:?}"
        ))),
    }
}

async fn mysql_index_shape<C: ConnectionTrait>(
    conn: &C,
    table: &str,
    index: &str,
) -> Result<Option<(String, bool)>, DbErr> {
    let stmt = Statement::from_sql_and_values(
        conn.get_database_backend(),
        "SELECT GROUP_CONCAT(column_name ORDER BY seq_in_index) AS cols, \
                CAST(MAX(non_unique) AS SIGNED) AS nu \
         FROM information_schema.statistics \
         WHERE table_schema = DATABASE() AND table_name = ? AND index_name = ?",
        vec![Value::from(table), Value::from(index)],
    );
    let Some(row) = conn.query_one_raw(stmt).await? else {
        return Ok(None);
    };
    let cols: Option<String> = row.try_get("", "cols")?;
    let non_unique: Option<i64> = row.try_get("", "nu")?;
    Ok(cols.map(|c| (c, non_unique == Some(0))))
}

#[cfg(test)]
mod tests;
