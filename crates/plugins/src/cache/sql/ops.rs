use super::{
    active_condition, now_unix_ms, stale_condition, unavailable, SqlCacheStore, KIND_VALUE,
};
use crate::cache::CacheError;
use sea_orm::sea_query::{Alias, Condition, Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
use std::sync::atomic::Ordering;
use std::time::Duration;

const EXPIRED_SWEEP_BATCH: u64 = 64;
const SWEEP_EVERY_WRITES: u64 = 16;

impl SqlCacheStore {
    pub(crate) async fn insert_if_absent(
        &self,
        key: &str,
        value: &[u8],
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        if value.len() > self.max_value_bytes() {
            return Err(CacheError::ValueTooLarge);
        }
        self.maybe_sweep().await;
        let now = now_unix_ms();
        let generation = self.current_generation().await?;
        let storage_key = self.storage_key(key);
        let entries_table = &self.tables().entries;
        let (expires_at, deadline_at) = self.compute_expiry(now, Some(ttl));
        let tx = self.database().begin().await.map_err(unavailable)?;
        let cleanup = Query::delete()
            .from_table(Alias::new(entries_table))
            .and_where(Expr::col(Alias::new("key")).eq(storage_key.clone()))
            .cond_where(stale_condition(now, generation))
            .to_owned();
        tx.execute(&cleanup).await.map_err(unavailable)?;
        let inserted = insert_value_if_absent(
            &tx,
            self.backend(),
            entries_table,
            &storage_key,
            value,
            expires_at,
            deadline_at,
            generation,
        )
        .await?;
        tx.commit().await.map_err(unavailable)?;
        Ok(inserted)
    }

    pub(crate) async fn touch(&self, key: &str, ttl: Duration) -> Result<bool, CacheError> {
        let now = now_unix_ms();
        let generation = self.current_generation().await?;
        let storage_key = self.storage_key(key);
        let (expires_at, deadline_at) = self.compute_expiry(now, Some(ttl));
        let update = Query::update()
            .table(Alias::new(&self.tables().entries))
            .value(Alias::new("expires_at"), expires_at)
            .value(Alias::new("deadline_at"), deadline_at)
            .and_where(Expr::col(Alias::new("key")).eq(storage_key))
            .and_where(Expr::col(Alias::new("kind")).eq(KIND_VALUE))
            .and_where(Expr::col(Alias::new("generation")).eq(generation))
            .cond_where(active_condition(now))
            .to_owned();
        let result = self
            .database()
            .execute(&update)
            .await
            .map_err(unavailable)?;
        Ok(result.rows_affected() > 0)
    }

    pub(crate) async fn invalidate(&self, key: &str) -> Result<(), CacheError> {
        let delete = Query::delete()
            .from_table(Alias::new(&self.tables().entries))
            .and_where(Expr::col(Alias::new("key")).eq(self.storage_key(key)))
            .to_owned();
        self.database()
            .execute(&delete)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    pub(crate) async fn remove_if_equal(
        &self,
        key: &str,
        expected: &str,
    ) -> Result<bool, CacheError> {
        self.remove_if_equal_bytes(key, expected.as_bytes()).await
    }

    pub(super) async fn remove_if_equal_bytes(
        &self,
        key: &str,
        expected: &[u8],
    ) -> Result<bool, CacheError> {
        let now = now_unix_ms();
        let generation = self.current_generation().await?;
        let delete = Query::delete()
            .from_table(Alias::new(&self.tables().entries))
            .and_where(Expr::col(Alias::new("key")).eq(self.storage_key(key)))
            .and_where(Expr::col(Alias::new("kind")).eq(KIND_VALUE))
            .and_where(Expr::col(Alias::new("generation")).eq(generation))
            .and_where(Expr::col(Alias::new("value")).eq(expected.to_vec()))
            .cond_where(active_condition(now))
            .to_owned();
        let result = self
            .database()
            .execute(&delete)
            .await
            .map_err(unavailable)?;
        Ok(result.rows_affected() > 0)
    }

    pub(crate) async fn compare_and_swap(
        &self,
        key: &str,
        expected: Option<&[u8]>,
        new: &[u8],
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        if new.len() > self.max_value_bytes() {
            return Err(CacheError::ValueTooLarge);
        }
        let now = now_unix_ms();
        let generation = self.current_generation().await?;
        let storage_key = self.storage_key(key);
        let entries_table = &self.tables().entries;
        let (expires_at, deadline_at) = self.compute_expiry(now, Some(ttl));
        match expected {
            None => {
                let tx = self.database().begin().await.map_err(unavailable)?;
                let cleanup = Query::delete()
                    .from_table(Alias::new(entries_table))
                    .and_where(Expr::col(Alias::new("key")).eq(storage_key.clone()))
                    .cond_where(
                        Condition::any()
                            .add(Expr::col(Alias::new("kind")).ne(KIND_VALUE))
                            .add(stale_condition(now, generation)),
                    )
                    .to_owned();
                tx.execute(&cleanup).await.map_err(unavailable)?;
                let written = insert_value_if_absent(
                    &tx,
                    self.backend(),
                    entries_table,
                    &storage_key,
                    new,
                    expires_at,
                    deadline_at,
                    generation,
                )
                .await?;
                tx.commit().await.map_err(unavailable)?;
                Ok(written)
            }
            Some(expected) => {
                let update = Query::update()
                    .table(Alias::new(entries_table))
                    .value(Alias::new("value"), new.to_vec())
                    .value(Alias::new("expires_at"), expires_at)
                    .value(Alias::new("deadline_at"), deadline_at)
                    .and_where(Expr::col(Alias::new("key")).eq(storage_key))
                    .and_where(Expr::col(Alias::new("kind")).eq(KIND_VALUE))
                    .and_where(Expr::col(Alias::new("generation")).eq(generation))
                    .and_where(Expr::col(Alias::new("value")).eq(expected.to_vec()))
                    .cond_where(active_condition(now))
                    .to_owned();
                let result = self
                    .database()
                    .execute(&update)
                    .await
                    .map_err(unavailable)?;
                Ok(result.rows_affected() > 0)
            }
        }
    }

    pub(crate) async fn invalidate_all(&self) -> Result<(), CacheError> {
        let meta_table = &self.tables().meta;
        let sql = match self.backend() {
            DbBackend::MySql => format!(
                "INSERT INTO {meta_table} (namespace, generation) VALUES (?, 1) \
                 ON DUPLICATE KEY UPDATE generation = generation + 1"
            ),
            DbBackend::Postgres => format!(
                "INSERT INTO {meta_table} (namespace, generation) VALUES ($1, 1) \
                 ON CONFLICT (namespace) DO UPDATE SET generation = {meta_table}.generation + 1"
            ),
            _ => format!(
                "INSERT INTO {meta_table} (namespace, generation) VALUES (?, 1) \
                 ON CONFLICT (namespace) DO UPDATE SET generation = generation + 1"
            ),
        };
        let statement = Statement::from_sql_and_values(
            self.backend(),
            sql,
            [self.namespace().to_owned().into()],
        );
        self.database()
            .execute_raw(statement)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    pub(super) async fn maybe_sweep(&self) {
        let count = self.writes_counter().fetch_add(1, Ordering::Relaxed);
        if !count.is_multiple_of(SWEEP_EVERY_WRITES) {
            return;
        }
        let now = now_unix_ms();
        let _ = self.sweep_expired(&self.tables().entries, now).await;
        let _ = self.sweep_expired(&self.tables().locks, now).await;
    }

    async fn sweep_expired(&self, table: &str, now: i64) -> Result<(), CacheError> {
        let expired = Condition::all()
            .add(Expr::col(Alias::new("expires_at")).is_not_null())
            .add(Expr::col(Alias::new("expires_at")).lte(now));
        let mut delete = Query::delete();
        delete.from_table(Alias::new(table));
        if self.backend() == DbBackend::MySql {
            delete.cond_where(expired).limit(EXPIRED_SWEEP_BATCH);
        } else {
            let batch = Query::select()
                .column(Alias::new("key"))
                .from(Alias::new(table))
                .cond_where(expired)
                .limit(EXPIRED_SWEEP_BATCH)
                .to_owned();
            delete.and_where(Expr::col(Alias::new("key")).in_subquery(batch));
        }
        self.database()
            .execute(&delete)
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
async fn insert_value_if_absent(
    conn: &impl ConnectionTrait,
    backend: DbBackend,
    entries_table: &str,
    storage_key: &str,
    value: &[u8],
    expires_at: Option<i64>,
    deadline_at: Option<i64>,
    generation: i64,
) -> Result<bool, CacheError> {
    let result = if backend == DbBackend::MySql {
        let statement = Statement::from_sql_and_values(
            DbBackend::MySql,
            format!(
                "INSERT IGNORE INTO {entries_table} \
                 (`key`, kind, value, counter, expires_at, deadline_at, generation) \
                 VALUES (?, ?, ?, NULL, ?, ?, ?)"
            ),
            [
                storage_key.into(),
                KIND_VALUE.into(),
                value.to_vec().into(),
                expires_at.into(),
                deadline_at.into(),
                generation.into(),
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
                KIND_VALUE.into(),
                value.to_vec().into(),
                Option::<i64>::None.into(),
                expires_at.into(),
                deadline_at.into(),
                generation.into(),
            ])
            .on_conflict(
                OnConflict::column(Alias::new("key"))
                    .do_nothing()
                    .to_owned(),
            )
            .to_owned();
        conn.execute(&insert).await
    };
    Ok(result.map_err(unavailable)?.rows_affected() == 1)
}
