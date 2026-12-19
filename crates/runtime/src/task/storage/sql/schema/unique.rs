use crate::task::storage::backend::unavailable;
use crate::task::storage::sql::driver::Index;
use crate::task::storage::TaskStoreError;
use sea_orm::{ConnectionTrait, DbBackend, Statement};

pub(super) async fn verify(
    database: &impl ConnectionTrait,
    table: &str,
    index: &Index,
) -> Result<(), TaskStoreError> {
    let backend = database.get_database_backend();
    let sql = match backend {
        DbBackend::Sqlite => {
            "SELECT l.\"unique\" AS unique_key, l.partial AS partial_key, s.sql AS definition
             FROM pragma_index_list(?, 'main') l
             JOIN main.sqlite_schema s ON s.name = l.name AND s.type = 'index'
             WHERE l.name = ?"
        }
        DbBackend::Postgres => {
            "SELECT i.indisunique AS unique_key, i.indisvalid AND i.indisready AS valid_key,
                    i.indnkeyatts::bigint AS key_count,
                    pg_catalog.pg_get_indexdef(i.indexrelid, 1, true) AS first_key,
                    pg_catalog.pg_get_indexdef(i.indexrelid, 2, true) AS second_key,
                    pg_catalog.pg_get_expr(i.indpred, i.indrelid) AS predicate
             FROM pg_catalog.pg_class t
             JOIN pg_catalog.pg_index i ON i.indrelid = t.oid
             JOIN pg_catalog.pg_class c ON c.oid = i.indexrelid
             WHERE pg_catalog.pg_table_is_visible(t.oid)
               AND t.relname = $1 AND c.relname = $2"
        }
        DbBackend::MySql => {
            "SELECT CAST(COUNT(*) AS SIGNED) AS key_count,
                    CAST(SUM(CASE WHEN NON_UNIQUE = 0 AND SUB_PART IS NULL THEN 1 ELSE 0 END) AS SIGNED) AS unique_count,
                    MAX(CASE WHEN SEQ_IN_INDEX = 1 THEN COLUMN_NAME END) AS first_key,
                    MAX(CASE WHEN SEQ_IN_INDEX = 2 THEN COLUMN_NAME END) AS second_key
             FROM information_schema.STATISTICS
             WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND INDEX_NAME = ?
             HAVING COUNT(*) > 0"
        }
        _ => return Ok(()),
    };
    let Some(row) = database
        .query_one_raw(Statement::from_sql_and_values(
            backend,
            sql,
            [table.into(), index.name.clone().into()],
        ))
        .await
        .map_err(unavailable)?
    else {
        return Ok(());
    };
    let expected: Vec<_> = index.columns.split(',').map(str::trim).collect();
    let valid = match backend {
        DbBackend::Sqlite => {
            let unique = row.try_get::<i64>("", "unique_key").map_err(unavailable)? == 1;
            let partial = row.try_get::<i64>("", "partial_key").map_err(unavailable)? == 1;
            let definition = row
                .try_get::<String>("", "definition")
                .map_err(unavailable)?;
            let columns = database
                .query_all_raw(Statement::from_sql_and_values(
                    backend,
                    "SELECT name, coll FROM pragma_index_xinfo(?, 'main') WHERE key = 1 ORDER BY seqno",
                    [index.name.clone().into()],
                ))
                .await
                .map_err(unavailable)?;
            let mut names = Vec::with_capacity(columns.len());
            let mut binary = true;
            for column in columns {
                names.push(
                    column
                        .try_get::<Option<String>>("", "name")
                        .map_err(unavailable)?,
                );
                binary &= column
                    .try_get::<Option<String>>("", "coll")
                    .map_err(unavailable)?
                    .is_some_and(|collation| collation.eq_ignore_ascii_case("binary"));
            }
            unique
                && binary
                && names.len() == expected.len()
                && names.iter().zip(&expected).all(|(name, expected)| {
                    name.as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case(expected))
                })
                && (!partial
                    || matching_predicate(
                        definition
                            .rsplit_once(" WHERE ")
                            .map(|(_, predicate)| predicate),
                        index.only,
                    ))
        }
        DbBackend::Postgres => {
            let valid = row.try_get::<bool>("", "valid_key").map_err(unavailable)?;
            if !valid {
                return Ok(());
            }
            row.try_get::<bool>("", "unique_key").map_err(unavailable)?
                && row.try_get::<i64>("", "key_count").map_err(unavailable)?
                    == expected.len() as i64
                && row
                    .try_get::<Option<String>>("", "first_key")
                    .map_err(unavailable)?
                    .as_deref()
                    == expected.first().copied()
                && row
                    .try_get::<Option<String>>("", "second_key")
                    .map_err(unavailable)?
                    .as_deref()
                    == expected.get(1).copied()
                && matching_predicate(
                    row.try_get::<Option<String>>("", "predicate")
                        .map_err(unavailable)?
                        .as_deref(),
                    index.only,
                )
        }
        DbBackend::MySql => {
            row.try_get::<i64>("", "key_count").map_err(unavailable)? == expected.len() as i64
                && row
                    .try_get::<i64>("", "unique_count")
                    .map_err(unavailable)?
                    == expected.len() as i64
                && row
                    .try_get::<Option<String>>("", "first_key")
                    .map_err(unavailable)?
                    .as_deref()
                    == expected.first().copied()
                && row
                    .try_get::<Option<String>>("", "second_key")
                    .map_err(unavailable)?
                    .as_deref()
                    == expected.get(1).copied()
        }
        _ => true,
    };
    if valid {
        Ok(())
    } else {
        tracing::error!(table, index = %index.name, "task storage unique index does not match its required key");
        Err(TaskStoreError::SchemaMismatch)
    }
}

fn matching_predicate(actual: Option<&str>, expected: Option<&str>) -> bool {
    fn normalize(value: &str) -> String {
        value
            .chars()
            .filter(|character| {
                !character.is_ascii_whitespace() && !matches!(character, '(' | ')' | '"' | '`')
            })
            .flat_map(char::to_lowercase)
            .collect()
    }
    actual.is_none()
        || actual
            .zip(expected)
            .is_some_and(|(actual, expected)| normalize(actual) == normalize(expected))
}
