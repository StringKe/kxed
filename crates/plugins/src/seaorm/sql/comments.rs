//! 框架内部表在 MySQL / TiDB 上的中文表、列与索引注释：建表片段与存量表补齐。

use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement};
use crate::seaorm::SqlDialect;
use std::collections::HashMap;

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

/// 为已存在的 MySQL / TiDB 表补齐表、列与索引注释；其余方言直接返回，注释已一致时不发 DDL。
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
    let Some(existing) = table_comment_of(db, backend, table).await? else {
        return Ok(());
    };
    let quoted = quote_ident(table);
    if existing != spec.comment {
        db.execute_unprepared(&format!(
            "ALTER TABLE {quoted} COMMENT = '{}'",
            escape(spec.comment)
        ))
        .await?;
    }
    let columns = column_comments_of(db, backend, table).await?;
    for column in &spec.columns {
        let Some(existing) = columns.get(column.name) else {
            continue;
        };
        if existing == column.comment {
            continue;
        }
        db.execute_unprepared(&format!(
            "ALTER TABLE {quoted} MODIFY COLUMN {} {} COMMENT '{}'",
            quote_ident(column.name),
            without_primary_key(&column.definition),
            escape(column.comment)
        ))
        .await?;
    }
    let indexes = index_comments_of(db, backend, table).await?;
    for index in &spec.indexes {
        let Some(existing) = indexes.get(index.name.as_str()) else {
            continue;
        };
        if existing == index.comment {
            continue;
        }
        let kind = if index.unique {
            "UNIQUE INDEX"
        } else {
            "INDEX"
        };
        db.execute_unprepared(&format!(
            "ALTER TABLE {quoted} DROP INDEX {}",
            quote_ident(&index.name)
        ))
        .await?;
        db.execute_unprepared(&format!(
            "ALTER TABLE {quoted} ADD {kind} {} ({}) COMMENT '{}'",
            quote_ident(&index.name),
            index.columns,
            escape(index.comment)
        ))
        .await?;
    }
    Ok(())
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

async fn index_comments_of(
    db: &impl ConnectionTrait,
    backend: DbBackend,
    table: &str,
) -> Result<HashMap<String, String>, DbErr> {
    let stmt = Statement::from_sql_and_values(
        backend,
        "SELECT INDEX_NAME, INDEX_COMMENT FROM information_schema.STATISTICS \
         WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND SEQ_IN_INDEX = 1",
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
