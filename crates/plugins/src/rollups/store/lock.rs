use crate::rollups::error::RollupError;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, OwnedMutexGuard};

const DEFAULT_LOCK_TTL: Duration = Duration::from_secs(120);

/// 刻度与按天重算共用的写锁：进程内用 Tokio 互斥锁，注册 `CachePlugin` 后叠用跨进程租约锁。
#[derive(Clone)]
pub struct RollupWriteLock {
    #[cfg(feature = "cache")]
    key: String,
    local: Arc<Mutex<()>>,
    #[cfg(feature = "cache")]
    cache: Option<crate::cache::Cache>,
}

/// 持有写锁的 RAII 守卫；持锁期间按租约 1/3 周期自动续租，释放或丢弃时先取消续租再解除分布式与本地锁。
pub struct WriteLockGuard {
    // 声明顺序决定 Drop 顺序：先停后台续租，再释分布式租约，最后释本地互斥锁。
    #[cfg(feature = "cache")]
    renewal: Option<crate::cache::CacheLockRenewal>,
    #[cfg(feature = "cache")]
    distributed: Option<crate::cache::CacheLock>,
    _local: OwnedMutexGuard<()>,
}

impl WriteLockGuard {
    /// 后台续租是否已确认丢失分布式租约；未绑定分布式缓存时恒为 `false`。
    pub fn is_lost(&self) -> bool {
        #[cfg(feature = "cache")]
        if let Some(renewal) = &self.renewal {
            return renewal.is_lost();
        }
        false
    }

    /// 等待直至后台续租确认丢失分布式租约；未绑定分布式缓存或正常释放前保持挂起。
    pub async fn lost(&self) {
        #[cfg(feature = "cache")]
        if let Some(renewal) = &self.renewal {
            renewal.lost().await;
            return;
        }
        std::future::pending::<()>().await;
    }

    /// 显式释放写锁（先取消后台续租，再异步释放分布式租约，避免 Drop 后台延迟）。
    pub async fn release(self) {
        #[cfg(feature = "cache")]
        let Self {
            renewal,
            distributed,
            _local,
        } = self;
        #[cfg(not(feature = "cache"))]
        let Self { _local } = self;
        #[cfg(feature = "cache")]
        drop(renewal);
        #[cfg(feature = "cache")]
        if let Some(lock) = distributed {
            let _ = Box::pin(lock.release()).await;
        }
        drop(_local);
    }
}

impl RollupWriteLock {
    pub fn new(prefix: &str) -> Self {
        #[cfg(not(feature = "cache"))]
        let _ = prefix;
        Self {
            #[cfg(feature = "cache")]
            key: format!("rollups:{prefix}write_lock"),
            local: Arc::new(Mutex::new(())),
            #[cfg(feature = "cache")]
            cache: None,
        }
    }

    #[cfg(feature = "cache")]
    #[must_use]
    pub fn with_cache(mut self, cache: crate::cache::Cache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// 在 `wait` 时限内尝试取得写锁；超时返回 `RollupError::Busy`。
    pub async fn acquire_for(
        &self,
        wait: Duration,
        lease_duration: Duration,
    ) -> Result<WriteLockGuard, RollupError> {
        let ttl = if lease_duration.is_zero() {
            DEFAULT_LOCK_TTL
        } else {
            lease_duration
        };
        let deadline = tokio::time::Instant::now() + wait;
        let local = tokio::time::timeout_at(deadline, self.local.clone().lock_owned())
            .await
            .map_err(|_| {
                RollupError::Busy("timed out waiting for local rollup write lock".to_owned())
            })?;
        #[cfg(feature = "cache")]
        let (distributed, renewal) = if let Some(cache) = &self.cache {
            let lock = acquire_distributed(cache, &self.key, ttl, deadline).await?;
            let renewal = lock.spawn_renewal(ttl);
            (Some(lock), Some(renewal))
        } else {
            (None, None)
        };
        #[cfg(not(feature = "cache"))]
        let _ = ttl;
        Ok(WriteLockGuard {
            #[cfg(feature = "cache")]
            renewal,
            #[cfg(feature = "cache")]
            distributed,
            _local: local,
        })
    }
}

#[cfg(feature = "cache")]
async fn acquire_distributed(
    cache: &crate::cache::Cache,
    key: &str,
    ttl: Duration,
    deadline: tokio::time::Instant,
) -> Result<crate::cache::CacheLock, RollupError> {
    loop {
        match cache.try_lock(key.to_owned(), ttl).await {
            Ok(Some(lock)) => return Ok(lock),
            Ok(None) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(RollupError::Busy(
                        "rollup write lock is held by another worker".to_owned(),
                    ));
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "rollup distributed lock backend failed; aborting write lock acquisition"
                );
                return Err(RollupError::Unavailable(format!(
                    "rollup lock backend error: {error}"
                )));
            }
        }
    }
}
