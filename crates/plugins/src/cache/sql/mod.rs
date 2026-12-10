//! SQL 缓存后端：基于 `SeaOrmPlugin` 连接，兼容 SQLite / PostgreSQL / MySQL，支持自定义 [`CacheTables`]。

mod backend;
mod counter;
mod lock;
mod ops;
mod schema;
mod sorted;

pub(crate) use schema::cache_migrations_unchecked;
pub use schema::{cache_migrations, cache_migrations_for};

use crate::cache::{CacheError, CacheTables};
use sea_orm::sea_query::{Alias, Condition, Expr, ExprTrait, Query};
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

    pub(super) fn idle_timeout(&self) -> Option<Duration> {
        self.inner.idle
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
