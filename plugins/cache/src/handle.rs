use crate::{CacheError, CacheKey, CacheValue};
use std::sync::Arc;

pub(crate) type LocalCache = moka::future::Cache<CacheKey, CacheValue>;

/// 两种后端共用的 key 上限：Redis key 带前缀与 generation，Local key 计入字节预算。
pub const MAX_KEY_BYTES: usize = 1_024;

/// `CachePlugin` provide 的句柄，经 `ctx.state::<Cache>()` 读取。Local 与 Redis 后端返回同样的 `Result`，
/// 业务代码换后端不改调用。
#[derive(Clone)]
pub struct Cache {
    backend: Backend,
}

#[derive(Clone)]
pub(crate) enum Backend {
    Local {
        cache: Arc<LocalCache>,
        max_bytes: u64,
    },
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
            Backend::Local { cache, .. } => Ok(cache.get(key).await),
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.get(key).await,
        }
    }

    /// 超限的值返回 `ValueTooLarge`，同一 key 的旧值随之失效，调用方不会继续读到被替换前的数据。
    pub async fn insert(
        &self,
        key: impl Into<CacheKey>,
        value: impl Into<CacheValue>,
    ) -> Result<(), CacheError> {
        let (key, value) = (key.into(), value.into());
        check_key(&key)?;
        match &self.backend {
            Backend::Local { cache, max_bytes } => {
                if (key.len() + value.len()) as u64 > *max_bytes {
                    cache.invalidate(&key).await;
                    return Err(CacheError::ValueTooLarge);
                }
                cache.insert(key, value).await;
                Ok(())
            }
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.insert(&key, &value).await,
        }
    }

    pub async fn invalidate(&self, key: &str) -> Result<(), CacheError> {
        check_key(key)?;
        match &self.backend {
            Backend::Local { cache, .. } => {
                cache.invalidate(key).await;
                Ok(())
            }
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.invalidate(key).await,
        }
    }

    /// Redis 后端对其他进程的可见延迟上界是 `cache.redis.generation_refresh`。
    pub async fn invalidate_all(&self) -> Result<(), CacheError> {
        match &self.backend {
            Backend::Local { cache, .. } => {
                cache.invalidate_all();
                Ok(())
            }
            #[cfg(feature = "redis")]
            Backend::Redis(redis) => redis.invalidate_all().await,
        }
    }

    /// 先跑完挂起的维护再读统计；Redis 后端的容量归服务端管，返回 `None`。
    pub async fn local_usage(&self) -> Option<CacheUsage> {
        match &self.backend {
            Backend::Local { cache, .. } => {
                cache.run_pending_tasks().await;
                Some(CacheUsage {
                    entries: cache.entry_count(),
                    weighted_bytes: cache.weighted_size(),
                })
            }
            #[cfg(feature = "redis")]
            Backend::Redis(_) => None,
        }
    }
}

fn check_key(key: &str) -> Result<(), CacheError> {
    if key.len() > MAX_KEY_BYTES {
        Err(CacheError::KeyTooLarge)
    } else {
        Ok(())
    }
}
