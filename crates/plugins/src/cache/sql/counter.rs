use super::{
    active_condition, duration_ms, now_unix_ms, stale_condition, unavailable, SqlCacheStore,
    KIND_COUNTER,
};
use crate::cache::CacheError;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement, TransactionTrait};
use std::time::Duration;

const MAX_RETRIES: usize = 8;

impl SqlCacheStore {
    /// 原子累加计数器；不存在或已过期时以 `delta` 创建并设置 `ttl`，已有计数不延长过期时间；普通值或溢出返回 `NotACounter`。
    pub(crate) async fn increment(
        &self,
        key: &str,
        delta: i64,
        ttl: Duration,
    ) -> Result<i64, CacheError> {
        let storage_key = self.storage_key(key);
        for attempt in 0..MAX_RETRIES {
            match self.increment_once(&storage_key, delta, ttl).await {
                Ok(Some(value)) => return Ok(value),
                Ok(None) => continue,
                Err(AttemptError::Busy) if attempt + 1 < MAX_RETRIES => {
                    tokio::task::yield_now().await;
                }
                Err(AttemptError::Busy) => return Err(CacheError::Unavailable),
                Err(AttemptError::Cache(error)) => return Err(error),
            }
        }
        Err(CacheError::Unavailable)
    }

    async fn increment_once(
        &self,
        storage_key: &str,
        delta: i64,
        ttl: Duration,
    ) -> Result<Option<i64>, AttemptError> {
        let now = now_unix_ms();
        let expires_at = now.saturating_add(duration_ms(ttl));
        let entries_table = &self.tables().entries;
        let tx = self.database().begin().await.map_err(map_db_err)?;

        let cleanup = Query::delete()
            .from_table(Alias::new(entries_table))
            .and_where(Expr::col(Alias::new("key")).eq(storage_key))
            .cond_where(stale_condition(now, self.generation_expr()))
            .to_owned();
        tx.execute(&cleanup).await.map_err(map_db_err)?;

        if insert_counter_if_absent(&tx, self, storage_key, delta, expires_at).await? {
            tx.commit().await.map_err(map_db_err)?;
            return Ok(Some(delta));
        }

        let row = select_counter_row(&tx, self, storage_key, now).await?;
        let Some(row) = row else {
            tx.rollback().await.map_err(map_db_err)?;
            return Ok(None);
        };
        let kind: i16 = row.try_get("", "kind").map_err(map_db_err)?;
        if kind != KIND_COUNTER {
            tx.rollback().await.map_err(map_db_err)?;
            return Err(AttemptError::Cache(CacheError::NotACounter));
        }
        let current: i64 = row
            .try_get::<Option<i64>>("", "counter")
            .map_err(map_db_err)?
            .ok_or(AttemptError::Cache(CacheError::NotACounter))?;
        let generation: i64 = row.try_get("", "generation").map_err(map_db_err)?;
        let next = current
            .checked_add(delta)
            .ok_or(AttemptError::Cache(CacheError::NotACounter))?;

        let update = Query::update()
            .table(Alias::new(entries_table))
            .value(Alias::new("counter"), next)
            .and_where(Expr::col(Alias::new("key")).eq(storage_key))
            .and_where(Expr::col(Alias::new("kind")).eq(KIND_COUNTER))
            .and_where(Expr::col(Alias::new("generation")).eq(generation))
            .cond_where(active_condition(now))
            .to_owned();
        let updated = tx.execute(&update).await.map_err(map_db_err)?;
        if updated.rows_affected() == 0 {
            tx.rollback().await.map_err(map_db_err)?;
            return Ok(None);
        }
        tx.commit().await.map_err(map_db_err)?;
        Ok(Some(next))
    }
}

async fn insert_counter_if_absent(
    conn: &impl ConnectionTrait,
    store: &SqlCacheStore,
    storage_key: &str,
    delta: i64,
    expires_at: i64,
) -> Result<bool, AttemptError> {
    let entries_table = &store.tables().entries;
    let meta_table = &store.tables().meta;
    let result = if store.backend() == DbBackend::MySql {
        let statement = Statement::from_sql_and_values(
            DbBackend::MySql,
            format!(
                "INSERT IGNORE INTO {entries_table} \
                 (`key`, kind, value, counter, expires_at, deadline_at, generation) \
                 VALUES (?, ?, ?, ?, ?, ?, \
                 COALESCE((SELECT generation FROM {meta_table} WHERE namespace = ?), 0))"
            ),
            [
                storage_key.into(),
                KIND_COUNTER.into(),
                Vec::<u8>::new().into(),
                delta.into(),
                expires_at.into(),
                expires_at.into(),
                store.namespace().to_owned().into(),
            ],
        );
        conn.execute_raw(statement).await
    } else {
        let insert = Query::insert()
            .into_table(Alias::new(entries_table))
            .columns([
                Alias::new("key"),
                Alias::new("kind"),
                Alias::new("value"),
                Alias::new("counter"),
                Alias::new("expires_at"),
                Alias::new("deadline_at"),
                Alias::new("generation"),
            ])
            .values_panic([
                storage_key.into(),
                KIND_COUNTER.into(),
                Vec::<u8>::new().into(),
                delta.into(),
                expires_at.into(),
                expires_at.into(),
                store.generation_expr(),
            ])
            .on_conflict(
                OnConflict::column(Alias::new("key"))
                    .do_nothing()
                    .to_owned(),
            )
            .to_owned();
        conn.execute(&insert).await
    };
    Ok(result.map_err(map_db_err)?.rows_affected() == 1)
}

async fn select_counter_row(
    conn: &impl ConnectionTrait,
    store: &SqlCacheStore,
    storage_key: &str,
    now: i64,
) -> Result<Option<sea_orm::QueryResult>, AttemptError> {
    let backend = store.backend();
    let entries_table = &store.tables().entries;
    let meta_table = &store.tables().meta;
    let namespace = store.namespace().to_owned();
    let statement = match backend {
        DbBackend::Postgres => Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "SELECT kind, counter, generation FROM {entries_table} \
                 WHERE \"key\" = $1 \
                 AND generation = COALESCE((SELECT generation FROM {meta_table} WHERE namespace = $2), 0) \
                 AND (expires_at IS NULL OR expires_at > $3) FOR UPDATE"
            ),
            [storage_key.into(), namespace.into(), now.into()],
        ),
        DbBackend::MySql => Statement::from_sql_and_values(
            DbBackend::MySql,
            format!(
                "SELECT kind, counter, generation FROM {entries_table} \
                 WHERE `key` = ? \
                 AND generation = COALESCE((SELECT generation FROM {meta_table} WHERE namespace = ?), 0) \
                 AND (expires_at IS NULL OR expires_at > ?) FOR UPDATE"
            ),
            [storage_key.into(), namespace.into(), now.into()],
        ),
        _ => Statement::from_sql_and_values(
            backend,
            format!(
                "SELECT kind, counter, generation FROM {entries_table} \
                 WHERE \"key\" = ? \
                 AND generation = COALESCE((SELECT generation FROM {meta_table} WHERE namespace = ?), 0) \
                 AND (expires_at IS NULL OR expires_at > ?)"
            ),
            [storage_key.into(), namespace.into(), now.into()],
        ),
    };
    conn.query_one_raw(statement).await.map_err(map_db_err)
}

enum AttemptError {
    Busy,
    Cache(CacheError),
}

impl From<CacheError> for AttemptError {
    fn from(error: CacheError) -> Self {
        Self::Cache(error)
    }
}

fn map_db_err(error: DbErr) -> AttemptError {
    let text = error.to_string();
    if text.contains("database is locked")
        || text.contains("SQLITE_BUSY")
        || text.contains("deadlock")
        || text.contains("could not serialize")
    {
        return AttemptError::Busy;
    }
    AttemptError::Cache(unavailable(error))
}
