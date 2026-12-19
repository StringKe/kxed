use super::statement;
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, DbBackend, DbErr};

#[cfg(any(
    feature = "cache-sql",
    feature = "notify",
    feature = "domain-events-sql"
))]
pub(crate) async fn begin_change(
    db: &(impl ConnectionTrait + sea_orm::TransactionTrait<Transaction = sea_orm::DatabaseTransaction>),
    table: &str,
) -> Result<(sea_orm::DatabaseTransaction, String), DbErr> {
    let tx = db
        .begin_with_options(sea_orm::TransactionOptions {
            sqlite_transaction_mode: Some(sea_orm::SqliteTransactionMode::Immediate),
            ..Default::default()
        })
        .await?;
    let schema = super::schema_name(&tx).await?;
    if tx.get_database_backend() == DbBackend::Postgres {
        tx.execute_unprepared(&format!(
            "LOCK TABLE {schema}.{table} IN ACCESS EXCLUSIVE MODE"
        ))
        .await?;
    }
    Ok((tx, schema))
}

pub(crate) struct Index<'a> {
    pub table: &'a str,
    pub name: String,
    pub columns: &'static str,
    pub unique: bool,
    pub comment: Option<&'static str>,
}

impl<'a> Index<'a> {
    pub(crate) fn new(table: &'a str, name: String, columns: &'static str) -> Self {
        Self {
            table,
            name,
            columns,
            unique: false,
            comment: None,
        }
    }

    pub(crate) fn with_comment(mut self, comment: &'static str) -> Self {
        self.comment = Some(comment);
        self
    }

    fn kind(&self) -> &'static str {
        if self.unique {
            "UNIQUE INDEX"
        } else {
            "INDEX"
        }
    }

    fn mysql_comment(&self) -> String {
        match self.comment {
            Some(comment) => format!(
                " COMMENT '{}'",
                comment.replace('\\', "\\\\").replace('\'', "''")
            ),
            None => String::new(),
        }
    }

    pub(crate) fn inline(&self) -> String {
        format!(
            ", {} {} ({}){}",
            self.kind(),
            self.name,
            self.columns,
            self.mysql_comment()
        )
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

    /// MySQL / TiDB 上单独补建索引的语句，带索引中文注释。
    pub(crate) fn separate_mysql(&self) -> String {
        format!(
            "CREATE {} {} ON {} ({}){}",
            self.kind(),
            self.name,
            self.table,
            self.columns,
            self.mysql_comment()
        )
    }
}

#[cfg(any(
    feature = "auth",
    feature = "cache-sql",
    feature = "reliable-push-sql",
    feature = "search",
    feature = "session",
    feature = "state-machine",
    feature = "webhook-sql",
))]
/// MySQL 和 TiDB 的索引名只在所属表中唯一。
pub(crate) async fn current(
    db: &impl crate::seaorm::AsConnection,
    probes: &[impl AsRef<str>],
    indexes: &[Index<'_>],
) -> Result<bool, DbErr> {
    if !crate::seaorm::schema_current(db, probes, &[] as &[&str]).await? {
        return Ok(false);
    }
    present(db.as_connection(), indexes).await
}

pub(crate) async fn present(
    db: &impl ConnectionTrait,
    indexes: &[Index<'_>],
) -> Result<bool, DbErr> {
    for index in indexes.iter().filter(|index| index.unique) {
        if !unique_key_matches(db, index).await? {
            return Ok(false);
        }
    }
    let ordinary = indexes.iter().filter(|index| !index.unique);
    let expected = ordinary.clone().count();
    if expected == 0 {
        return Ok(true);
    }
    let backend = db.get_database_backend();
    let (catalog, pair) = match backend {
        DbBackend::Postgres => (
            "pg_catalog.pg_index x JOIN pg_catalog.pg_class t ON t.oid = x.indrelid \
             JOIN pg_catalog.pg_class i ON i.oid = x.indexrelid \
             JOIN pg_catalog.pg_namespace n ON n.oid = t.relnamespace \
             WHERE n.nspname = current_schema() AND pg_catalog.pg_table_is_visible(t.oid) \
               AND x.indisvalid AND x.indisready",
            "(t.relname = ? AND i.relname = ?)",
        ),
        DbBackend::Sqlite => (
            "main.sqlite_master WHERE type = 'index'",
            "(tbl_name = ? COLLATE NOCASE AND name = ? COLLATE NOCASE)",
        ),
        _ => (
            "information_schema.statistics WHERE table_schema = DATABASE() AND seq_in_index = 1",
            "(table_name = ? AND index_name = ?)",
        ),
    };
    let predicate = vec![pair; expected].join(" OR ");
    let sql = format!("SELECT COUNT(*) FROM {catalog} AND ({predicate})");
    let values = ordinary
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
    Ok(count == expected as i64)
}

pub(crate) async fn key_columns(
    db: &impl ConnectionTrait,
    index: &Index<'_>,
) -> Result<Vec<Option<String>>, DbErr> {
    let backend = db.get_database_backend();
    let sql = match backend {
        DbBackend::Postgres => {
            "SELECT a.attname::text FROM pg_catalog.pg_class t \
             JOIN pg_catalog.pg_index x ON x.indrelid = t.oid \
             JOIN pg_catalog.pg_class i ON i.oid = x.indexrelid \
             CROSS JOIN LATERAL unnest(x.indkey) WITH ORDINALITY AS k(num, pos) \
             LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.num \
             JOIN pg_catalog.pg_namespace n ON n.oid = t.relnamespace \
             WHERE n.nspname = current_schema() AND pg_catalog.pg_table_is_visible(t.oid) \
               AND t.relname = lower(?) AND i.relname = lower(?) \
               AND x.indisunique = ? AND x.indisvalid AND x.indisready AND x.indpred IS NULL \
               AND k.pos <= x.indnkeyatts ORDER BY k.pos"
        }
        DbBackend::Sqlite => {
            "SELECT c.name FROM pragma_index_list(?, 'main') i JOIN pragma_index_info(i.name, 'main') c \
             WHERE i.name = ? COLLATE NOCASE AND i.\"unique\" = ? AND i.partial = 0 ORDER BY c.seqno"
        }
        _ => {
            "SELECT CASE WHEN sub_part IS NULL THEN column_name END \
             FROM information_schema.statistics WHERE table_schema = DATABASE() \
               AND table_name = ? AND index_name = ? AND non_unique = ? ORDER BY seq_in_index"
        }
    };
    let unique = if backend == DbBackend::MySql {
        !index.unique
    } else {
        index.unique
    };
    let values = vec![
        index.table.into(),
        index.name.as_str().into(),
        unique.into(),
    ];
    db.query_all_raw(statement(backend, sql, values))
        .await?
        .into_iter()
        .map(|row| row.try_get_by_index(0))
        .collect()
}

#[cfg(any(
    feature = "cache-sql",
    feature = "notify",
    feature = "domain-events-sql"
))]
pub(crate) fn matches_columns(
    db: &impl ConnectionTrait,
    columns: &[Option<String>],
    expected: &str,
) -> bool {
    let mut actual = columns.iter();
    expected.split(',').all(|entry| {
        let key = entry.split_ascii_whitespace().next().unwrap_or_default();
        actual.next().and_then(Option::as_deref).is_some_and(|col| {
            if db.get_database_backend() == DbBackend::Postgres {
                col == key
            } else {
                col.eq_ignore_ascii_case(key)
            }
        })
    }) && actual.next().is_none()
}

#[cfg(any(feature = "cache-sql", feature = "domain-events-sql"))]
pub(crate) async fn definition_matches(
    db: &impl ConnectionTrait,
    index: &Index<'_>,
) -> Result<bool, DbErr> {
    Ok(matches_columns(
        db,
        &key_columns(db, index).await?,
        index.columns,
    ))
}

async fn unique_key_matches(db: &impl ConnectionTrait, index: &Index<'_>) -> Result<bool, DbErr> {
    let backend = db.get_database_backend();
    let rows = key_columns(db, index).await?;
    let mut expected: Vec<_> = index.columns.split(',').map(str::trim).collect();
    if rows.len() != expected.len() {
        return Ok(false);
    }
    for row in rows {
        let Some(actual) = row else {
            return Ok(false);
        };
        let Some(position) = expected.iter().position(|key| {
            if backend == DbBackend::Postgres {
                actual == *key
            } else {
                actual.eq_ignore_ascii_case(key)
            }
        }) else {
            return Ok(false);
        };
        expected.swap_remove(position);
    }
    Ok(true)
}

#[cfg(any(
    feature = "session",
    feature = "state-machine",
    feature = "auth",
    feature = "notify",
    feature = "domain-events-sql"
))]
pub(crate) async fn ensure(db: &impl ConnectionTrait, indexes: &[Index<'_>]) -> Result<(), DbErr> {
    if db.get_database_backend() != DbBackend::MySql {
        for index in indexes {
            db.execute_unprepared(&index.separate()).await?;
        }
    }
    repair(db, indexes).await
}

/// 已有表不会重放建表语句里的内联索引。并发补建时报错，只有目标表上已出现目标索引才算成功。
pub(crate) async fn repair(db: &impl ConnectionTrait, indexes: &[Index<'_>]) -> Result<(), DbErr> {
    if present(db, indexes).await? {
        return Ok(());
    }
    if db.get_database_backend() != DbBackend::MySql {
        return Err(DbErr::Custom(
            "missing or invalid indexes after creation".into(),
        ));
    }
    let tidb = crate::seaorm::connection::dialect::detect(db).await? == SqlDialect::TiDb;
    for index in indexes {
        let only = std::slice::from_ref(index);
        if present(db, only).await? {
            continue;
        }
        let sql = if tidb {
            index.separate_mysql()
        } else {
            format!(
                "CREATE {} {} ON {} ({}){} ALGORITHM=INPLACE LOCK=NONE",
                index.kind(),
                index.name,
                index.table,
                index.columns,
                index.mysql_comment()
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
