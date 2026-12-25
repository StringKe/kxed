use super::{TaskStoreError, TaskTables, indexes};
use crate::task::storage::backend::unavailable;
use crate::task::storage::sql::driver::{create_index, quoted};
use sea_orm::DatabaseConnection;
use sea_orm::sqlx::{AssertSqlSafe, Connection, PgConnection, Row, raw_sql};
use std::collections::HashMap;

/// 已有表在事务外补建。专用连接关闭时释放会话锁，超时设置不回到连接池。
pub(super) async fn add(
    database: &DatabaseConnection,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let mut session = database
        .get_postgres_connection_pool()
        .acquire()
        .await
        .map_err(unavailable)?
        .detach();
    let built = build(&mut session, tables).await;
    built.and(session.close().await.map_err(unavailable))
}

async fn build(session: &mut PgConnection, tables: &TaskTables) -> Result<(), TaskStoreError> {
    raw_sql("SET statement_timeout = 0; SET lock_timeout = 0; SELECT set_config(name, '0', false) FROM pg_settings WHERE name = 'client_connection_check_interval'")
        .execute(&mut *session)
        .await
        .map_err(unavailable)?;
    // 等锁的语句持有快照，会与等待旧快照退出的 CONCURRENTLY 互等。
    while !raw_sql("SELECT pg_try_advisory_lock(1803052388, 1952543595)")
        .fetch_one(&mut *session)
        .await
        .and_then(|row| row.try_get::<bool, _>(0))
        .map_err(unavailable)?
    {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let names = quoted(&[&tables.records, &tables.cron_schedules]);
    let query = format!(
        "SELECT t.relname::text, c.relname::text, i.indisvalid AND i.indisready,
                EXISTS (SELECT 1 FROM pg_catalog.pg_stat_progress_create_index p WHERE p.relid = t.oid),
                pg_catalog.quote_ident(n.nspname)::text
         FROM pg_catalog.pg_class t
         JOIN pg_catalog.pg_namespace n ON n.oid = t.relnamespace
         LEFT JOIN pg_catalog.pg_index i ON i.indrelid = t.oid
         LEFT JOIN pg_catalog.pg_class c ON c.oid = i.indexrelid
         WHERE pg_catalog.pg_table_is_visible(t.oid) AND t.relkind IN ('r', 'p')
           AND t.relname IN ({names})"
    );
    let mut existing = HashMap::<String, (String, HashMap<String, (bool, bool)>)>::new();
    for row in raw_sql(AssertSqlSafe(query))
        .fetch_all(&mut *session)
        .await
        .map_err(unavailable)?
    {
        let table = row.try_get::<String, _>(0).map_err(unavailable)?;
        let schema = row.try_get::<String, _>(4).map_err(unavailable)?;
        let entries = &mut existing
            .entry(table)
            .or_insert_with(|| (schema, HashMap::new()))
            .1;
        if let Some(name) = row.try_get::<Option<String>, _>(1).map_err(unavailable)? {
            entries.insert(
                name,
                (
                    row.try_get(2).map_err(unavailable)?,
                    row.try_get(3).map_err(unavailable)?,
                ),
            );
        }
    }
    for (table, index) in indexes(tables) {
        let Some((schema, entries)) = existing.get(table) else {
            continue;
        };
        match entries.get(&index.name) {
            Some((true, _)) => continue,
            Some((false, true)) => return Err(TaskStoreError::Unavailable),
            Some((false, false)) => {
                let drop = format!("DROP INDEX CONCURRENTLY IF EXISTS {schema}.{}", index.name);
                raw_sql(AssertSqlSafe(drop))
                    .execute(&mut *session)
                    .await
                    .map_err(unavailable)?;
            }
            None => {}
        }
        raw_sql(AssertSqlSafe(create_index(table, &index, true)))
            .execute(&mut *session)
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}
