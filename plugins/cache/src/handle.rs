use crate::local::LocalBackend;
use crate::{CacheError, CacheKey, CacheValue};
use std::future::Future;
use std::time::Duration;

/// 两种后端共用的 key 上限：Redis key 带前缀与 generation，Local key 计入字节预算。
pub const MAX_KEY_BYTES: usize = 1_024;

/// 逐 key 期限的上限，与 `cache.time_to_live` 的配置上限相同。
pub const MAX_TTL: Duration = crate::config::MAX_EXPIRATION;

/// `CachePlugin` provide 的句柄，经 `ctx.state::<Cache>()` 读取。Local 与 Redis 后端返回同样的 `Result`，
/// 业务代码换后端不改调用。
#[derive(Clone)]
pub struct Cache {
    backend: Backend,
}

#[derive(Clone)]
pub(crate) enum Backend {
    Local(LocalBackend),
    #[cfg(feature = "redis")]
    Redis(crate::redis::RedisCache),
}

/// Local 后端的瞬时占用：条目数与 weigher 计出的字节数，统计在维护结束时更新。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheUsage {
    pub entries: u64,
    pub weighted_bytes: u64,
}

impl Cache {
    pub(crate) fn new(backend: Backend) -> Self {
        Self { backend }
    }

    #[cfg(test)]
    pub(crate) fn backend(&self) -> &Backend {
        &self.backend
    }

    pub async fn get(&self, key: &str) -> Result<Option<CacheValue>, CacheError> {
        check_key(key)?;
        match &self.backend {
            Backend::Local(local) => Ok(local.get(key).await),
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.get(key).await,
        }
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
        match &self.backend {
            Backend::Local(local) => local.insert(key, value, ttl).await,
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.insert(&key, &value, ttl).await,
        }
    }

    /// key 不存在（含已过期）时写入并返回 `true`，已存在时不改动并返回 `false`。
    /// Redis 后端是 `SET NX PX`，全集群只有一个调用方得到 `true`；进程内后端只在本进程内互斥。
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
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.insert_if_absent(&key, &value, ttl).await,
        }
    }

    /// 原子加 `delta` 并返回新值；key 不存在时从 0 开始并按 `ttl` 设期限，之后的累加不续期。
    /// 计数不是缓存值：`get` 对计数 key 返回 `None`，key 上已有普通值时返回 `NotACounter`。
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
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.increment(&key, delta, ttl).await,
        }
    }

    /// 命中直接返回；未命中时调用 `compute`，以 `insert_if_absent` 写入并返回先写入者的值。
    /// 并发未命中的调用方各自计算一次，但都拿到同一个值；`compute` 出错时不写入。
    pub async fn get_or_compute<V, E, F, Fut>(
        &self,
        key: impl Into<CacheKey>,
        ttl: Duration,
        compute: F,
    ) -> Result<CacheValue, E>
    where
        V: Into<CacheValue>,
        E: From<CacheError>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
    {
        let key = key.into();
        if let Some(value) = self.get(&key).await? {
            return Ok(value);
        }
        let value: CacheValue = compute().await?.into();
        if self
            .insert_if_absent(key.clone(), value.clone(), ttl)
            .await?
        {
            return Ok(value);
        }
        Ok(self.get(&key).await?.unwrap_or(value))
    }

    pub async fn invalidate(&self, key: &str) -> Result<(), CacheError> {
        check_key(key)?;
        match &self.backend {
            Backend::Local(local) => {
                local.invalidate(key).await;
                Ok(())
            }
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.invalidate(key).await,
        }
    }

    /// Redis 后端对其他进程的可见延迟上界是 `cache.redis.generation_refresh`。
    pub async fn invalidate_all(&self) -> Result<(), CacheError> {
        match &self.backend {
            Backend::Local(local) => {
                local.cache.invalidate_all();
                Ok(())
            }
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.invalidate_all().await,
        }
    }

    /// 先跑完挂起的维护再读统计；Redis 后端的容量归服务端管，返回 `None`。
    pub async fn local_usage(&self) -> Option<CacheUsage> {
        match &self.backend {
            Backend::Local(local) => {
                local.cache.run_pending_tasks().await;
                Some(CacheUsage {
                    entries: local.cache.entry_count(),
                    weighted_bytes: local.cache.weighted_size(),
                })
            }
            #[cfg(feature = "redis")]
            Backend::Redis(_) => None,
        }
    }
}

fn clamp(ttl: Duration) -> Duration {
    ttl.clamp(Duration::from_millis(1), MAX_TTL)
}

fn check_key(key: &str) -> Result<(), CacheError> {
    if key.len() > MAX_KEY_BYTES {
        Err(CacheError::KeyTooLarge)
    } else {
        Ok(())
    }
}
