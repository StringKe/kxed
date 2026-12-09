//! SQL 缓存后端：基于 `SeaOrmPlugin` 连接，兼容 SQLite / PostgreSQL / MySQL，支持自定义 [`CacheTables`]。

mod counter;
mod lock;
mod ops;
mod schema;
mod sorted;

pub use schema::{cache_migrations, cache_migrations_for};
pub(crate) use schema::cache_migrations_unchecked;

use crate::cache::{CacheBackend, CacheError, CacheFuture, CacheKey, CacheTables, CacheValue};
use sea_orm::sea_query::{Alias, Condition, Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbBackend, DbErr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub(super) const KIND_VALUE: i16 = 0;
pub(super) const KIND_COUNTER: i16 = 1;
const DEFAULT_MAX_VALUE_BYTES: usize = 1_048_576;

/// 基于 SQL 数据库（SQLite、PostgreSQL、MySQL）的缓存后端实现。
#[derive(Clone)]
pub struct SqlCacheStore {
    inner: Arc<Inner>,
}

/// [`SqlCacheStore`] 的统一后端命名别名。
pub type SqlCacheBackend = SqlCacheStore;

struct Inner {
    database: DatabaseConnection,
    tables: CacheTables,
    namespace: String,
    live: Option<Duration>,
    idle: Option<Duration>,
    max_value_bytes: usize,
    writes: AtomicU64,
}

impl std::fmt::Debug for SqlCacheStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqlCacheStore")
            .field("backend", &self.inner.database.get_database_backend())
            .field("tables", &self.inner.tables)
            .field("namespace", &self.inner.namespace)
            .field("max_value_bytes", &self.inner.max_value_bytes)
            .finish()
    }
}

impl SqlCacheStore {
    /// 基于已连接的 [`DatabaseConnection`] 构造 SQL 缓存存储（使用默认 `kxed_cache_*` 表名）。
    pub fn new(database: DatabaseConnection) -> Result<Self, CacheError> {
        if matches!(database.inner, DatabaseConnectionType::Disconnected) {
            return Err(CacheError::Unavailable);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                database,
                tables: CacheTables::default(),
                namespace: "default".to_owned(),
                live: None,
                idle: None,
                max_value_bytes: DEFAULT_MAX_VALUE_BYTES,
                writes: AtomicU64::new(0),
            }),
        })
    }

    /// 绑定自定义物理表名配置并校验合法性与互不重复。
    pub fn with_tables(self, tables: CacheTables) -> Result<Self, CacheError> {
        tables.validate().map_err(|_| CacheError::InvalidArgument)?;
        let mut inner = self.inner.clone_inner();
        inner.tables = tables;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// 按统一前缀绑定物理表名配置（如 `"app_"` -> `app_cache_*`）。
    pub fn with_table_prefix(self, prefix: &str) -> Result<Self, CacheError> {
        let tables = CacheTables::with_prefix(prefix).map_err(|_| CacheError::InvalidArgument)?;
        self.with_tables(tables)
    }

    pub fn tables(&self) -> &CacheTables {
        &self.inner.tables
    }

    /// 绑定逻辑命名空间前缀；同库内不同命名空间彼此隔离，`invalidate_all` 仅作用于当前命名空间。
    pub fn with_namespace(self, namespace: impl Into<String>) -> Self {
        let mut inner = self.inner.clone_inner();
        let ns = namespace.into();
        inner.namespace = if ns.is_empty() {
            "default".to_owned()
        } else {
            ns
        };
        Self {
            inner: Arc::new(inner),
        }
    }

    /// 设置默认绝对生存时间与空闲过期时间。
    pub fn with_expiration(self, live: Option<Duration>, idle: Option<Duration>) -> Self {
        let mut inner = self.inner.clone_inner();
        inner.live = live;
        inner.idle = idle;
        Self {
            inner: Arc::new(inner),
        }
    }

    /// 设置单条缓存值允许的最大字节数。
    pub fn with_max_value_bytes(self, max_value_bytes: usize) -> Self {
        let mut inner = self.inner.clone_inner();
        inner.max_value_bytes = max_value_bytes;
        Self {
            inner: Arc::new(inner),
        }
    }

    /// 幂等创建默认 SQL 缓存表与索引；PostgreSQL 下并发迁移由 advisory lock 串行化。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), CacheError> {
        schema::migrate(database, &CacheTables::default()).await
    }

    /// 幂等创建指定 [`CacheTables`] 的 SQL 缓存表与索引。
    pub async fn migrate_with_tables(
        database: &DatabaseConnection,
        tables: &CacheTables,
    ) -> Result<(), CacheError> {
        tables.validate().map_err(|_| CacheError::InvalidArgument)?;
        schema::migrate(database, tables).await
    }

    pub(super) fn database(&self) -> &DatabaseConnection {
        &self.inner.database
    }

    pub(super) fn backend(&self) -> DbBackend {
        self.inner.database.get_database_backend()
    }

    pub(super) fn namespace(&self) -> &str {
        &self.inner.namespace
    }

    pub(super) fn max_value_bytes(&self) -> usize {
        self.inner.max_value_bytes
    }

    pub(super) fn writes_counter(&self) -> &AtomicU64 {
        &self.inner.writes
    }

    pub(super) fn storage_key(&self, key: &str) -> String {
        format!("{}:{key}", self.inner.namespace)
    }

    pub(super) async fn current_generation(&self) -> Result<i64, CacheError> {
        let select = Query::select()
            .column(Alias::new("generation"))
            .from(Alias::new(&self.inner.tables.meta))
            .and_where(Expr::col(Alias::new("namespace")).eq(self.inner.namespace.clone()))
            .to_owned();
        let row = self
            .database()
            .query_one(&select)
            .await
            .map_err(unavailable)?;
        match row {
            Some(row) => row.try_get::<i64>("", "generation").map_err(unavailable),
            None => Ok(0),
        }
    }

    pub(crate) async fn get(&self, key: &str) -> Result<Option<CacheValue>, CacheError> {
        let now = now_unix_ms();
        let generation = self.current_generation().await?;
        let storage_key = self.storage_key(key);
        let entries_table = &self.inner.tables.entries;
        let select = Query::select()
            .columns([
                Alias::new("kind"),
                Alias::new("value"),
                Alias::new("deadline_at"),
            ])
            .from(Alias::new(entries_table))
            .and_where(Expr::col(Alias::new("key")).eq(storage_key.clone()))
            .and_where(Expr::col(Alias::new("generation")).eq(generation))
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
        if value.len() > self.inner.max_value_bytes {
            return Ok(None);
        }
        if let Some(idle) = self.inner.idle {
            let deadline_at: Option<i64> = row.try_get("", "deadline_at").map_err(unavailable)?;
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
        if value.len() > self.inner.max_value_bytes {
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
        let generation = self.current_generation().await?;
        let (expires_at, deadline_at) = self.compute_expiry(now, ttl);
        let insert = Query::insert()
            .into_table(Alias::new(&self.inner.tables.entries))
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

    pub(super) fn compute_expiry(
        &self,
        now: i64,
        ttl: Option<Duration>,
    ) -> (Option<i64>, Option<i64>) {
        let deadline_at = ttl
            .or(self.inner.live)
            .map(|live| now.saturating_add(duration_ms(live)));
        let idle_at = self
            .inner
            .idle
            .map(|idle| now.saturating_add(duration_ms(idle)));
        let expires_at = match (deadline_at, idle_at) {
            (Some(a), Some(b)) => Some(std::cmp::min(a, b)),
            (a, None) => a,
            (None, b) => b,
        };
        (expires_at, deadline_at)
    }
}

impl CacheBackend for SqlCacheStore {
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
}

impl Inner {
    fn clone_inner(&self) -> Self {
        Self {
            database: self.database.clone(),
            tables: self.tables.clone(),
            namespace: self.namespace.clone(),
            live: self.live,
            idle: self.idle,
            max_value_bytes: self.max_value_bytes,
            writes: AtomicU64::new(self.writes.load(Ordering::Relaxed)),
        }
    }
}

pub(super) fn active_condition(now: i64) -> Condition {
    Condition::any()
        .add(Expr::col(Alias::new("expires_at")).is_null())
        .add(Expr::col(Alias::new("expires_at")).gt(now))
}

pub(super) fn stale_condition(now: i64, generation: i64) -> Condition {
    Condition::any()
        .add(Expr::col(Alias::new("generation")).ne(generation))
        .add(
            Condition::all()
                .add(Expr::col(Alias::new("expires_at")).is_not_null())
                .add(Expr::col(Alias::new("expires_at")).lte(now)),
        )
}

pub(super) use kxed_core::clock::now_unix_ms_i64 as now_unix_ms;
pub(super) use kxed_utils::time::duration_ms_i64 as duration_ms;

pub(super) fn unavailable(error: DbErr) -> CacheError {
    let kind = match error {
        DbErr::ConnectionAcquire(_) => "pool",
        DbErr::Conn(_) => "connection",
        DbErr::Exec(_) | DbErr::Query(_) => "statement",
        _ => "other",
    };
    tracing::debug!(kind, "sql cache query failed");
    CacheError::Unavailable
}
