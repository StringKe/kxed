//! 框架内部表在 MySQL / TiDB 上的中文表、列与索引注释：建表片段与存量表补齐。

use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement};
use crate::seaorm::SqlDialect;
use std::collections::{HashMap, HashSet};

/// 转义注释文本中的反斜杠与单引号。
pub(crate) fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\'', "''")
}

/// 列或索引的内联注释子句；SQLite / PostgreSQL 返回空串。
pub(crate) fn column_comment(dialect: SqlDialect, text: &str) -> String {
    if dialect.is_mysql_family() {
        format!(" COMMENT '{}'", escape(text))
    } else {
        String::new()
    }
}

/// 表选项注释子句；SQLite / PostgreSQL 返回空串。
pub(crate) fn table_comment(dialect: SqlDialect, text: &str) -> String {
    if dialect.is_mysql_family() {
        format!(" COMMENT = '{}'", escape(text))
    } else {
        String::new()
    }
}

/// 待补齐注释的列：`definition` 是不含 `COMMENT` 的 MySQL / TiDB 列定义，须与建表定义一致。
#[derive(Clone)]
pub(crate) struct CommentedColumn {
    pub name: &'static str,
    pub definition: String,
    pub comment: &'static str,
}

/// 待补齐注释的索引：与建表内联索引共用名称、列清单与唯一性。
pub(crate) struct CommentedIndex {
    pub name: String,
    pub unique: bool,
    pub columns: &'static str,
    pub comment: &'static str,
}

/// 一张内部表的完整注释声明。
pub(crate) struct TableComments<'a> {
    pub table: &'a str,
    pub comment: &'static str,
    pub columns: Vec<CommentedColumn>,
    pub indexes: Vec<CommentedIndex>,
}

fn quote_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// TiDB 与 MySQL 不允许在 `MODIFY COLUMN` 里重复主键约束（TiDB 报 8200），去掉列内 `PRIMARY KEY` 后原主键保持不变。
fn without_primary_key(definition: &str) -> String {
    let trimmed = definition.trim();
    let upper = trimmed.to_ascii_uppercase();
    match upper.strip_suffix("PRIMARY KEY") {
        Some(stripped) => trimmed[..stripped.len()].trim_end().to_string(),
        None => trimmed.to_string(),
    }
}

/// 为已存在的 MySQL / TiDB 表合并补齐表与列注释，并仅在声明索引缺失时幂等补建带注释的索引。
/// MySQL 与 TiDB 均不支持原地改索引注释，已有索引保持原样、绝不删建；表与列注释已对齐时不发 DDL。
pub(crate) async fn ensure(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    spec: &TableComments<'_>,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let backend = db.get_database_backend();
    if backend != DbBackend::MySql {
        return Ok(());
    }
    let table = spec.table;
    let Some(existing_table_comment) = table_comment_of(db, backend, table).await? else {
        return Ok(());
    };
    let quoted = quote_ident(table);
    let columns = column_comments_of(db, backend, table).await?;
    let mut clauses = Vec::new();
    if existing_table_comment != spec.comment {
        clauses.push(format!("COMMENT = '{}'", escape(spec.comment)));
    }
    for column in &spec.columns {
        let Some(existing) = columns.get(column.name) else {
            continue;
        };
        if existing == column.comment {
            continue;
        }
        clauses.push(format!(
            "MODIFY COLUMN {} {} COMMENT '{}'",
            quote_ident(column.name),
            without_primary_key(&column.definition),
            escape(column.comment)
        ));
    }
    if !clauses.is_empty() {
        db.execute_unprepared(&format!("ALTER TABLE {quoted} {}", clauses.join(", ")))
            .await?;
    }
    if spec.indexes.is_empty() {
        return Ok(());
    }
    let existing_indexes = index_names_of(db, backend, table).await?;
    for index in &spec.indexes {
        if existing_indexes.contains(index.name.as_str()) {
            continue;
        }
        if !index_columns_present(&columns, index.columns) {
            continue;
        }
        let kind = if index.unique {
            "UNIQUE INDEX"
        } else {
            "INDEX"
        };
        let comment = if index.comment.is_empty() {
            String::new()
        } else {
            format!(" COMMENT '{}'", escape(index.comment))
        };
        let sql = format!(
            "CREATE {kind} {} ON {quoted} ({}){comment}",
            quote_ident(&index.name),
            index.columns
        );
        if let Err(err) = db.execute_unprepared(&sql).await {
            if is_duplicate_index_error(&err)
                || index_exists(db, backend, table, &index.name).await?
            {
                continue;
            }
            return Err(err);
        }
    }
    Ok(())
}

fn index_columns_present(columns: &HashMap<String, String>, index_columns: &str) -> bool {
    let mut parts = index_columns.split(',').peekable();
    if parts.peek().is_none() {
        return false;
    }
    parts.all(|part| {
        let token = part.split_ascii_whitespace().next().unwrap_or_default();
        let name = token
            .split('(')
            .next()
            .unwrap_or_default()
            .trim_matches('`');
        !name.is_empty() && columns.keys().any(|col| col.eq_ignore_ascii_case(name))
    })
}

fn is_duplicate_index_error(error: &DbErr) -> bool {
    let text = error.to_string().to_ascii_lowercase();
    text.contains("duplicate key name") || text.contains("1061")
}

async fn table_comment_of(
    db: &impl ConnectionTrait,
    backend: DbBackend,
    table: &str,
) -> Result<Option<String>, DbErr> {
    let stmt = Statement::from_sql_and_values(
        backend,
        "SELECT TABLE_COMMENT FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
        [table.into()],
    );
    let rows = db.query_all_raw(stmt).await?;
    match rows.first() {
        Some(row) => Ok(Some(row.try_get_by_index(0)?)),
        None => Ok(None),
    }
}

async fn column_comments_of(
    db: &impl ConnectionTrait,
    backend: DbBackend,
    table: &str,
) -> Result<HashMap<String, String>, DbErr> {
    let stmt = Statement::from_sql_and_values(
        backend,
        "SELECT COLUMN_NAME, COLUMN_COMMENT FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
        [table.into()],
    );
    let mut map = HashMap::new();
    for row in db.query_all_raw(stmt).await? {
        let name: String = row.try_get_by_index(0)?;
        let comment: String = row.try_get_by_index(1)?;
        map.insert(name, comment);
    }
    Ok(map)
}

async fn index_names_of(
    db: &impl ConnectionTrait,
    backend: DbBackend,
    table: &str,
) -> Result<HashSet<String>, DbErr> {
    let stmt = Statement::from_sql_and_values(
        backend,
        "SELECT INDEX_NAME FROM information_schema.STATISTICS \
         WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND SEQ_IN_INDEX = 1",
        [table.into()],
    );
    let mut names = HashSet::new();
    for row in db.query_all_raw(stmt).await? {
        let name: String = row.try_get_by_index(0)?;
        names.insert(name);
    }
    Ok(names)
}

async fn index_exists(
    db: &impl ConnectionTrait,
    backend: DbBackend,
    table: &str,
    index_name: &str,
) -> Result<bool, DbErr> {
    let stmt = Statement::from_sql_and_values(
        backend,
        "SELECT 1 FROM information_schema.STATISTICS \
         WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND INDEX_NAME = ? LIMIT 1",
        [table.into(), index_name.into()],
    );
    Ok(db.query_one_raw(stmt).await?.is_some())
}

#[cfg(test)]
mod unit_tests {
    use super::{index_columns_present, is_duplicate_index_error, without_primary_key};
    use sea_orm::DbErr;
    use std::collections::HashMap;

    #[test]
    fn without_primary_key_strips_trailing_pk_case_insensitively() {
        assert_eq!(
            without_primary_key("BIGINT NOT NULL PRIMARY KEY"),
            "BIGINT NOT NULL"
        );
        assert_eq!(
            without_primary_key("VARCHAR(64) NOT NULL primary key "),
            "VARCHAR(64) NOT NULL"
        );
        assert_eq!(without_primary_key("TEXT NOT NULL"), "TEXT NOT NULL");
    }

    #[test]
    fn index_columns_present_validates_columns_and_ignores_modifiers() {
        let cols = HashMap::from([
            ("actor_id".to_owned(), String::new()),
            ("created_at".to_owned(), String::new()),
            ("id".to_owned(), String::new()),
        ]);
        assert!(index_columns_present(&cols, "actor_id, created_at, id"));
        assert!(index_columns_present(
            &cols,
            "`ACTOR_ID`(128) DESC, created_at ASC, id"
        ));
        assert!(!index_columns_present(&cols, "actor_id, missing_col"));
        assert!(!index_columns_present(&cols, ""));
    }

    #[test]
    fn is_duplicate_index_error_recognizes_mysql_and_tidb_codes() {
        assert!(is_duplicate_index_error(&DbErr::Custom(
            "ERROR 1061 (42000): Duplicate key name 'idx_a'".into()
        )));
        assert!(!is_duplicate_index_error(&DbErr::Custom(
            "ERROR 1091 (42000): Can't DROP 'idx_a'".into()
        )));
    }
}
