use super::{KIND_VALUE, SqlCacheStore, active_condition, duration_ms, now_unix_ms, unavailable};
use crate::cache::{CacheBackend, CacheError, CacheFuture, CacheKey, CacheValue};
use sea_orm::ConnectionTrait;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, OnConflict, Query};
use std::time::Duration;

impl SqlCacheStore {
    pub(crate) async fn get(&self, key: &str) -> Result<Option<CacheValue>, CacheError> {
        let now = now_unix_ms();
        let storage_key = self.storage_key(key);
        let entries_table = &self.tables().entries;
        let select = Query::select()
            .columns([
                Alias::new("kind"),
                Alias::new("value"),
                Alias::new("deadline_at"),
                Alias::new("generation"),
            ])
            .from(Alias::new(entries_table))
            .and_where(Expr::col(Alias::new("key")).eq(storage_key.clone()))
            .and_where(Expr::col(Alias::new("generation")).eq(self.generation_expr()))
            .cond_where(active_condition(now))
            .to_owned();
        let Some(row) = self
            .database()
            .query_one(&select)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let kind: i16 = row.try_get("", "kind").map_err(unavailable)?;
        if kind != KIND_VALUE {
            return Ok(None);
        }
        let value: Vec<u8> = row.try_get("", "value").map_err(unavailable)?;
        if value.len() > self.max_value_bytes() {
            return Ok(None);
        }
        if let Some(idle) = self.idle_timeout() {
            let deadline_at: Option<i64> = row.try_get("", "deadline_at").map_err(unavailable)?;
            let generation: i64 = row.try_get("", "generation").map_err(unavailable)?;
            let idle_end = now.saturating_add(duration_ms(idle));
            let next_expiry =
                deadline_at.map_or(idle_end, |deadline| std::cmp::min(deadline, idle_end));
            let update = Query::update()
                .table(Alias::new(entries_table))
                .value(Alias::new("expires_at"), next_expiry)
                .and_where(Expr::col(Alias::new("key")).eq(storage_key))
                .and_where(Expr::col(Alias::new("generation")).eq(generation))
                .and_where(Expr::col(Alias::new("kind")).eq(KIND_VALUE))
                .to_owned();
            self.database()
                .execute(&update)
                .await
                .map_err(unavailable)?;
        }
        Ok(Some(CacheValue::from(value)))
    }

    pub(crate) async fn insert(
        &self,
        key: &str,
        value: &[u8],
        ttl: Option<Duration>,
    ) -> Result<(), CacheError> {
        let storage_key = self.storage_key(key);
        if value.len() > self.max_value_bytes() {
            if let Err(err) = self.invalidate(key).await {
                tracing::warn!(
                    target: "kxed::cache::sql",
                    key,
                    error = %err,
                    "failed to invalidate stale sql cache entry after oversized value rejection"
                );
            }
            return Err(CacheError::ValueTooLarge);
        }
        self.maybe_sweep().await;
        let now = now_unix_ms();
        let (expires_at, deadline_at) = self.compute_expiry(now, ttl);
        let insert = Query::insert()
            .into_table(Alias::new(&self.tables().entries))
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
                self.generation_expr(),
            ])
            .on_conflict(
                OnConflict::column(Alias::new("key"))
                    .update_columns([
                        Alias::new("kind"),
                        Alias::new("value"),
                        Alias::new("counter"),
                        Alias::new("expires_at"),
                        Alias::new("deadline_at"),
                        Alias::new("generation"),
                    ])
                    .to_owned(),
            )
            .to_owned();
        self.database()
            .execute(&insert)
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}

impl CacheBackend for SqlCacheStore {
    fn locality(&self) -> crate::cache::CacheLocality {
        if crate::seaorm::is_connection_process_local(self.database()) {
            crate::cache::CacheLocality::ProcessLocal
        } else {
            crate::cache::CacheLocality::Shared
        }
    }

    fn get<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<Option<CacheValue>, CacheError>> {
        Box::pin(Self::get(self, key))
    }

    fn insert<'a>(
        &'a self,
        key: CacheKey,
        value: CacheValue,
        ttl: Option<Duration>,
    ) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(async move { Self::insert(self, &key, &value, ttl).await })
    }

    fn insert_if_absent<'a>(
        &'a self,
        key: CacheKey,
        value: CacheValue,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(async move { Self::insert_if_absent(self, &key, &value, ttl).await })
    }

    fn increment<'a>(
        &'a self,
        key: CacheKey,
        delta: i64,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<i64, CacheError>> {
        Box::pin(async move { Self::increment(self, &key, delta, ttl).await })
    }

    fn touch<'a>(
        &'a self,
        key: &'a str,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(Self::touch(self, key, ttl))
    }

    fn invalidate<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(Self::invalidate(self, key))
    }

    fn remove_if_equal<'a>(
        &'a self,
        key: &'a str,
        expected: &'a [u8],
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(Self::remove_if_equal_bytes(self, key, expected))
    }

    fn compare_and_swap<'a>(
        &'a self,
        key: CacheKey,
        expected: Option<&'a [u8]>,
        new: CacheValue,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(async move { Self::compare_and_swap(self, &key, expected, &new, ttl).await })
    }

    fn invalidate_all(&self) -> CacheFuture<'_, Result<(), CacheError>> {
        Box::pin(Self::invalidate_all(self))
    }

    fn lock<'a>(
        &'a self,
        key: CacheKey,
        owner: &'a str,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(async move { Self::lock(self, &key, owner, ttl).await })
    }

    fn renew<'a>(
        &'a self,
        key: &'a str,
        owner: &'a str,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(Self::renew(self, key, owner, ttl))
    }

    fn unlock<'a>(
        &'a self,
        key: &'a str,
        owner: &'a str,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(Self::unlock(self, key, owner))
    }

    fn sorted_add<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
        score: i64,
    ) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(Self::sorted_add(self, key, member, score))
    }

    fn sorted_incr<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
        delta: i64,
    ) -> CacheFuture<'a, Result<i64, CacheError>> {
        Box::pin(Self::sorted_incr(self, key, member, delta))
    }

    fn sorted_top<'a>(
        &'a self,
        key: &'a str,
        n: usize,
    ) -> CacheFuture<'a, Result<Vec<(String, i64)>, CacheError>> {
        Box::pin(Self::sorted_top(self, key, n))
    }

    fn sorted_rank<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
    ) -> CacheFuture<'a, Result<Option<usize>, CacheError>> {
        Box::pin(Self::sorted_rank(self, key, member))
    }

    fn sorted_score<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
    ) -> CacheFuture<'a, Result<Option<i64>, CacheError>> {
        Box::pin(Self::sorted_score(self, key, member))
    }

    fn sorted_remove<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(Self::sorted_remove(self, key, member))
    }

    fn sorted_expire<'a>(
        &'a self,
        key: &'a str,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(Self::sorted_expire(self, key, ttl))
    }

    fn sorted_clear<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(Self::sorted_clear(self, key))
    }

    fn sorted_len<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<u64, CacheError>> {
        Box::pin(Self::sorted_len(self, key))
    }

    fn sorted_range<'a>(
        &'a self,
        key: &'a str,
        offset: usize,
        limit: usize,
    ) -> CacheFuture<'a, Result<Vec<(String, i64)>, CacheError>> {
        Box::pin(Self::sorted_range(self, key, offset, limit))
    }

    fn sorted_add_many<'a>(
        &'a self,
        key: &'a str,
        entries: &'a [(String, i64)],
    ) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(Self::sorted_add_many(self, key, entries))
    }

    fn sorted_replace_all<'a>(
        &'a self,
        key: &'a str,
        entries: &'a [(String, i64)],
        ttl: Option<Duration>,
    ) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(Self::sorted_replace_all(self, key, entries, ttl))
    }

    fn sorted_around<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
        radius: usize,
    ) -> CacheFuture<'a, Result<Option<Vec<(u64, String, i64)>>, CacheError>> {
        Box::pin(Self::sorted_around(self, key, member, radius))
    }
}
