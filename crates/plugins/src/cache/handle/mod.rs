pub(crate) mod compute;
mod stale;
mod webhook;

pub use webhook::WEBHOOK_PROCESSING_TTL;

use crate::cache::local::LocalBackend;
use crate::cache::{CacheBackend, CacheError, CacheKey, CacheValue};
use kxed_core::plugin::PluginTasks;
use std::sync::Arc;
use std::time::Duration;

/// 两种后端共用的缓存键最大字节数。
pub const MAX_KEY_BYTES: usize = 1_024;

/// 单键 TTL 的上限，与 `cache.time_to_live` 的配置上限一致。
pub const MAX_TTL: Duration = crate::cache::config::MAX_EXPIRATION;

/// 统一的缓存与互斥锁操作句柄，对进程内 Moka 与共享 Redis 后端提供一致接口。
#[derive(Clone)]
pub struct Cache {
    backend: Backend,
    tasks: Option<PluginTasks>,
}

#[derive(Clone)]
pub(crate) enum Backend {
    Local(LocalBackend),
    #[cfg(feature = "cache-redis")]
    Redis(crate::cache::redis::RedisCache),
    #[cfg(feature = "cache-sql")]
    Sql(crate::cache::sql::SqlCacheStore),
    Custom(Arc<dyn CacheBackend>),
}

/// Local 后端的瞬时占用：条目数与 weigher 计出的字节数，统计在维护结束时更新。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheUsage {
    pub entries: u64,
    pub weighted_bytes: u64,
}

impl Cache {
    /// 构造一个默认配置的进程内有界内存缓存实例（64 MiB / 65536 条 / 5 分钟 TTL），适合测试与轻量单机使用。
    pub fn in_memory() -> Self {
        use kxed_core::ConfigSection;
        let config: crate::cache::CacheConfig =
            serde_json::from_value(crate::cache::CacheConfig::defaults())
                .expect("CacheConfig::defaults() must be valid");
        Self::new(Backend::Local(config.local_backend()))
    }

    /// 基于自定义 [`CacheBackend`] 构造缓存句柄。
    pub fn from_backend(backend: Arc<dyn CacheBackend>) -> Self {
        Self::new(Backend::Custom(backend))
    }

    pub(crate) fn new(backend: Backend) -> Self {
        Self {
            backend,
            tasks: None,
        }
    }

    /// 后台刷新交给 plugin 的受管任务组，drain 时等待它们结束。
    pub(crate) fn with_tasks(mut self, tasks: PluginTasks) -> Self {
        self.tasks = Some(tasks);
        self
    }

    pub(crate) fn tasks(&self) -> Option<&PluginTasks> {
        self.tasks.as_ref()
    }

    pub(crate) fn backend(&self) -> &Backend {
        &self.backend
    }

    fn backend_name(&self) -> &'static str {
        match &self.backend {
            Backend::Local(_) => "memory",
            #[cfg(feature = "cache-redis")]
            Backend::Redis(_) => "redis",
            #[cfg(feature = "cache-sql")]
            Backend::Sql(_) => "sql",
            Backend::Custom(_) => "custom",
        }
    }

    pub async fn get(&self, key: &str) -> Result<Option<CacheValue>, CacheError> {
        check_key(key)?;
        let started = kxed_core::debug_trace::is_recording().then(std::time::Instant::now);
        let res = match &self.backend {
            Backend::Local(local) => Ok(local.get(key).await),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.get(key).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.get(key).await,
            Backend::Custom(custom) => custom.get(key).await,
        };
        if let Some(started) = started {
            let outcome = match &res {
                Ok(Some(_)) => "hit",
                Ok(None) => "miss",
                Err(_) => "error",
            };
            crate::cache::trace::record_op(
                "get",
                self.backend_name(),
                key,
                outcome,
                started,
                res.is_err(),
            );
        }
        res
    }

    /// 期限取 `cache.time_to_live`。超限的值返回 `ValueTooLarge`，同一 key 的旧值随之失效。
    pub async fn insert(
        &self,
        key: impl Into<CacheKey>,
        value: impl Into<CacheValue>,
    ) -> Result<(), CacheError> {
        self.put(key.into(), value.into(), None).await
    }

    /// 本条记录的绝对期限改为 `ttl`，替代 `cache.time_to_live`；`time_to_idle` 仍然生效。
    pub async fn insert_with_ttl(
        &self,
        key: impl Into<CacheKey>,
        value: impl Into<CacheValue>,
        ttl: Duration,
    ) -> Result<(), CacheError> {
        self.put(key.into(), value.into(), Some(clamp(ttl))).await
    }

    async fn put(
        &self,
        key: CacheKey,
        value: CacheValue,
        ttl: Option<Duration>,
    ) -> Result<(), CacheError> {
        check_key(&key)?;
        let trace = kxed_core::debug_trace::is_recording()
            .then(|| (std::time::Instant::now(), key.to_string()));
        let res = match &self.backend {
            Backend::Local(local) => local.insert(key, value, ttl).await,
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.insert(&key, &value, ttl).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.insert(&key, &value, ttl).await,
            Backend::Custom(custom) => custom.insert(key, value, ttl).await,
        };
        if let Some((started, key_str)) = trace {
            crate::cache::trace::record_op(
                "set",
                self.backend_name(),
                &key_str,
                if res.is_ok() { "ok" } else { "error" },
                started,
                res.is_err(),
            );
        }
        res
    }

    /// 仅当键不存在（含已过期）时写入并返回 `true`，已存在时保持不变并返回 `false`；发出后超时或断连返回 [`CacheError::Indeterminate`]。
    pub async fn insert_if_absent(
        &self,
        key: impl Into<CacheKey>,
        value: impl Into<CacheValue>,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        let (key, value, ttl) = (key.into(), value.into(), clamp(ttl));
        check_key(&key)?;
        match &self.backend {
            Backend::Local(local) => local.insert_if_absent(key, value, ttl).await,
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.insert_if_absent(&key, &value, ttl).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.insert_if_absent(&key, &value, ttl).await,
            Backend::Custom(custom) => custom.insert_if_absent(key, value, ttl).await,
        }
    }

    /// 原子累加 `delta` 并返回新值；键不存在时从 0 创建并设 `ttl`，后续累加不延长过期时间，发出后超时返回 [`CacheError::Indeterminate`]。
    ///
    /// ```
    /// use kxed_plugins::cache::{Cache, CacheError};
    /// use std::time::Duration;
    ///
    /// /// 每个用户每分钟至多 `limit` 次。
    /// async fn take_quota(cache: &Cache, user: &str, limit: i64) -> Result<bool, CacheError> {
    ///     let used = cache.increment(format!("quota:{user}"), 1, Duration::from_secs(60)).await?;
    ///     Ok(used <= limit)
    /// }
    /// ```
    pub async fn increment(
        &self,
        key: impl Into<CacheKey>,
        delta: i64,
        ttl: Duration,
    ) -> Result<i64, CacheError> {
        let (key, ttl) = (key.into(), clamp(ttl));
        check_key(&key)?;
        match &self.backend {
            Backend::Local(local) => local.increment(key, delta, ttl).await,
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.increment(&key, delta, ttl).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.increment(&key, delta, ttl).await,
            Backend::Custom(custom) => custom.increment(key, delta, ttl).await,
        }
    }

    /// 将现存缓存值的绝对期限重设为 `ttl` 并返回 `true`；键不存在、已到期或存储为计数器时返回 `false`。
    pub async fn touch(&self, key: &str, ttl: Duration) -> Result<bool, CacheError> {
        check_key(key)?;
        let ttl = clamp(ttl);
        match &self.backend {
            Backend::Local(local) => Ok(local.touch(key, ttl).await),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.touch(key, ttl).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.touch(key, ttl).await,
            Backend::Custom(custom) => custom.touch(key, ttl).await,
        }
    }

    pub async fn invalidate(&self, key: &str) -> Result<(), CacheError> {
        check_key(key)?;
        let started = kxed_core::debug_trace::is_recording().then(std::time::Instant::now);
        let res = match &self.backend {
            Backend::Local(local) => {
                local.invalidate(key).await;
                Ok(())
            }
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.invalidate(key).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.invalidate(key).await,
            Backend::Custom(custom) => custom.invalidate(key).await,
        };
        if let Some(started) = started {
            crate::cache::trace::record_op(
                "invalidate",
                self.backend_name(),
                key,
                if res.is_ok() { "ok" } else { "error" },
                started,
                res.is_err(),
            );
        }
        res
    }

    /// key 上的值仍等于 `expected` 时删除并返回 `true`；比较与删除是一步，读到的值不会在删除前被换成别人的。
    pub(crate) async fn remove_if_equal(
        &self,
        key: &str,
        expected: &str,
    ) -> Result<bool, CacheError> {
        check_key(key)?;
        match &self.backend {
            Backend::Local(local) => Ok(local.remove_if_equal(key, expected.as_bytes()).await),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.remove_if_equal(key, expected).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.remove_if_equal(key, expected).await,
            Backend::Custom(custom) => custom.remove_if_equal(key, expected.as_bytes()).await,
        }
    }

    /// 原子比较并交换：当前值匹配 `expected`（`None` 代表不存在、已过期或为计数器）时写入 `new` 并返回 `true`；发出后超时返回 [`CacheError::Indeterminate`]。
    pub async fn compare_and_swap(
        &self,
        key: impl Into<CacheKey>,
        expected: Option<&[u8]>,
        new: impl Into<CacheValue>,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        let (key, new, ttl) = (key.into(), new.into(), clamp(ttl));
        check_key(&key)?;
        match &self.backend {
            Backend::Local(local) => local.compare_and_swap(key, expected, new, ttl).await,
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.compare_and_swap(&key, expected, &new, ttl).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.compare_and_swap(&key, expected, &new, ttl).await,
            Backend::Custom(custom) => custom.compare_and_swap(key, expected, new, ttl).await,
        }
    }

    /// Redis 后端在本地 generation 缓存到期后的缓存操作中重新查询，传播还包含查询耗时；SQL 后端立即递增命名空间代次。
    pub async fn invalidate_all(&self) -> Result<(), CacheError> {
        match &self.backend {
            Backend::Local(local) => {
                local.cache.invalidate_all();
                Ok(())
            }
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.invalidate_all().await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.invalidate_all().await,
            Backend::Custom(custom) => custom.invalidate_all().await,
        }
    }

    /// `backend = "memory"` 时先跑完挂起的维护再读统计；Redis 与 SQL 后端的容量归服务端管，返回 `None`。
    pub async fn memory_usage(&self) -> Option<CacheUsage> {
        match &self.backend {
            Backend::Local(local) => {
                local.cache.run_pending_tasks().await;
                let sorted = local.sorted.usage();
                Some(CacheUsage {
                    entries: local.cache.entry_count() + sorted.entries,
                    weighted_bytes: local.cache.weighted_size() + sorted.weighted_bytes,
                })
            }
            #[cfg(feature = "cache-redis")]
            Backend::Redis(_) => None,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(_) => None,
            Backend::Custom(custom) => custom.memory_usage().await,
        }
    }
}

pub(crate) fn clamp(ttl: Duration) -> Duration {
    ttl.clamp(Duration::from_millis(1), MAX_TTL)
}

pub(crate) fn check_key(key: &str) -> Result<(), CacheError> {
    if key.len() > MAX_KEY_BYTES {
        Err(CacheError::KeyTooLarge)
    } else {
        Ok(())
    }
}
