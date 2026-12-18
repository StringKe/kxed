use super::statement;
use crate::seaorm::{schema_current, AsConnection, SqlDialect};
use sea_orm::{ConnectionTrait, DbBackend, DbErr};

pub(crate) struct Index<'a> {
    pub table: &'a str,
    pub name: String,
    pub columns: &'static str,
    pub unique: bool,
}

impl<'a> Index<'a> {
    pub(crate) fn new(table: &'a str, name: String, columns: &'static str) -> Self {
        Self {
            table,
            name,
            columns,
            unique: false,
        }
    }

    fn kind(&self) -> &'static str {
        if self.unique {
            "UNIQUE INDEX"
        } else {
            "INDEX"
        }
    }

    pub(crate) fn inline(&self) -> String {
        format!(", {} {} ({})", self.kind(), self.name, self.columns)
    }

    pub(crate) fn separate(&self) -> String {
        format!(
            "CREATE {} IF NOT EXISTS {} ON {} ({})",
            self.kind(),
            self.name,
            self.table,
            self.columns
        )
    }
}

/// MySQL 和 TiDB 的索引名只在所属表中唯一。
pub(crate) async fn current(
    db: &impl AsConnection,
    probes: &[impl AsRef<str>],
    indexes: &[Index<'_>],
) -> Result<bool, DbErr> {
    if !schema_current(db, probes, &[] as &[&str]).await? {
        return Ok(false);
    }
    present(db.as_connection(), indexes).await
}

pub(crate) async fn present(
    db: &impl ConnectionTrait,
    indexes: &[Index<'_>],
) -> Result<bool, DbErr> {
    if indexes.is_empty() {
        return Ok(true);
    }
    let backend = db.get_database_backend();
    let (catalog, pair) = match backend {
        DbBackend::Postgres => (
            "pg_indexes WHERE schemaname = current_schema()",
            "(tablename = ? AND indexname = ?)",
        ),
        DbBackend::Sqlite => (
            "sqlite_master WHERE type = 'index'",
            "(tbl_name = ? COLLATE NOCASE AND name = ? COLLATE NOCASE)",
        ),
        _ => (
            "information_schema.statistics WHERE table_schema = DATABASE() AND seq_in_index = 1",
            "(table_name = ? AND index_name = ?)",
        ),
    };
    let predicate = vec![pair; indexes.len()].join(" OR ");
    let sql = format!("SELECT COUNT(*) FROM {catalog} AND ({predicate})");
    let values = indexes
        .iter()
        .flat_map(|index| [index.table, index.name.as_str()])
        .map(|name| {
            if backend == DbBackend::Postgres {
                name.to_ascii_lowercase().into()
            } else {
                name.into()
            }
        })
        .collect();
    let count: i64 = db
        .query_one_raw(statement(backend, &sql, values))
        .await?
        .ok_or_else(|| DbErr::RecordNotFound("index count".into()))?
        .try_get_by_index(0)?;
    Ok(count == indexes.len() as i64)
}

#[cfg(any(feature = "session", feature = "state-machine", feature = "auth"))]
pub(crate) async fn ensure(db: &impl ConnectionTrait, indexes: &[Index<'_>]) -> Result<(), DbErr> {
    if db.get_database_backend() == DbBackend::MySql {
        return repair(db, indexes).await;
    }
    for index in indexes {
        db.execute_unprepared(&index.separate()).await?;
    }
    Ok(())
}

/// 已有表不会重放建表语句里的内联索引。并发补建时报错，只有目标表上已出现目标索引才算成功。
pub(crate) async fn repair(db: &impl ConnectionTrait, indexes: &[Index<'_>]) -> Result<(), DbErr> {
    if db.get_database_backend() != DbBackend::MySql || present(db, indexes).await? {
        return Ok(());
    }
    let tidb = crate::seaorm::connection::dialect::detect(db).await? == SqlDialect::TiDb;
    for index in indexes {
        let only = std::slice::from_ref(index);
        if present(db, only).await? {
            continue;
        }
        let sql = if tidb {
            index.separate()
        } else {
            format!(
                "CREATE {} {} ON {} ({}) ALGORITHM=INPLACE LOCK=NONE",
                index.kind(),
                index.name,
                index.table,
                index.columns
            )
        };
        if let Err(error) = db.execute_unprepared(&sql).await {
            if !present(db, only).await? {
                return Err(error);
            }
        }
    }
    if !present(db, indexes).await? {
        return Err(DbErr::Custom("missing indexes after repair".into()));
    }
    Ok(())
}

#[cfg(all(
    test,
    feature = "auth-sql",
    feature = "cache-sql",
    feature = "reliable-push-sql",
    feature = "session-sql",
    feature = "state-machine-sql",
    feature = "webhook-sql",
    feature = "seaorm-sqlite",
))]
mod tests;
