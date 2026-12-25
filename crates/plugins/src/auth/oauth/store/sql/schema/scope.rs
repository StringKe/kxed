use super::{OAuthTables, specs};
use sea_orm::{ConnectionTrait, DbBackend, DbErr};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ScopeIndex {
    Missing,
    Legacy,
    Current,
}

/// 只替换旧版本的两个索引。升级可能在加列后中断，这时两个索引名都还在。
pub(super) async fn scope_indexes(
    connection: &impl ConnectionTrait,
    tables: &OAuthTables,
) -> Result<[ScopeIndex; 2], DbErr> {
    let backend = connection.get_database_backend();
    let sql = match backend {
        DbBackend::Postgres => {
            "SELECT i.relname::text, a.attname::text, CASE WHEN x.indisunique THEN 'y' ELSE 'n' END \
             FROM pg_class t JOIN pg_namespace n ON n.oid = t.relnamespace \
             JOIN pg_index x ON x.indrelid = t.oid JOIN pg_class i ON i.oid = x.indexrelid \
             CROSS JOIN LATERAL unnest(x.indkey) WITH ORDINALITY AS k(num, pos) \
             LEFT JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.num \
             WHERE n.nspname = current_schema() AND t.relname = lower(?) \
               AND pg_catalog.pg_table_is_visible(t.oid) AND x.indisvalid AND x.indisready \
               AND x.indpred IS NULL AND k.pos <= x.indnkeyatts \
               AND i.relname IN (lower(?), lower(?)) ORDER BY i.relname, k.pos"
        }
        DbBackend::Sqlite => {
            "SELECT i.name, c.name, CASE WHEN i.\"unique\" THEN 'y' ELSE 'n' END \
             FROM pragma_index_list(?, 'main') i JOIN pragma_index_info(i.name, 'main') c \
             WHERE i.partial = 0 AND i.name COLLATE NOCASE IN (?, ?) ORDER BY i.name, c.seqno"
        }
        _ => {
            "SELECT index_name, CASE WHEN sub_part IS NULL THEN column_name ELSE '' END, \
                    CASE WHEN non_unique = 0 THEN 'y' ELSE 'n' END \
             FROM information_schema.statistics WHERE table_schema = DATABASE() \
               AND table_name = ? AND index_name IN (?, ?) ORDER BY index_name, seq_in_index"
        }
    };
    let [external, subject] = specs(tables);
    let rows = connection
        .query_all_raw(crate::seaorm::sql::statement(
            backend,
            sql,
            vec![
                tables.identities.as_str().into(),
                external.name.as_str().into(),
                subject.name.as_str().into(),
            ],
        ))
        .await?;
    let mut columns = [Vec::new(), Vec::new()];
    for row in rows {
        let name: String = row.try_get_by_index(0)?;
        let column: String = row.try_get_by_index(1)?;
        let unique: String = row.try_get_by_index(2)?;
        let is_external = name.eq_ignore_ascii_case(&external.name);
        if is_external != (unique == "y") {
            return Err(DbErr::Custom(format!("unexpected uniqueness of {name}")));
        }
        columns[usize::from(!is_external)].push(if backend == DbBackend::Postgres {
            column
        } else {
            column.to_ascii_lowercase()
        });
    }
    let mut scoped = [ScopeIndex::Missing; 2];
    for (i, spec) in [external, subject].iter().enumerate() {
        if columns[i].is_empty() {
            continue;
        }
        let mut expected = spec.columns.split(", ");
        if expected.clone().eq(&columns[i]) {
            scoped[i] = ScopeIndex::Current;
        } else if expected.next() == Some("scope") && expected.eq(&columns[i]) {
            scoped[i] = ScopeIndex::Legacy;
        } else {
            return Err(DbErr::Custom(format!(
                "unexpected columns of {}",
                spec.name
            )));
        }
    }
    Ok(scoped)
}
