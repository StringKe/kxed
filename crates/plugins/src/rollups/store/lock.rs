use crate::rollups::clock::UtcDay;
use crate::rollups::error::RollupError;
use parking_lot::RwLock;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, OwnedMutexGuard};

const DEFAULT_LOCK_TTL: Duration = Duration::from_secs(15 * 60);
#[cfg(feature = "cache")]
const DONE_DAY_TTL: Duration = Duration::from_secs(7 * 86_400);

/// 刻度与按天重算共用的写锁：进程内用 Tokio 互斥锁，注册 `CachePlugin` 后叠用跨进程租约锁。
#[derive(Clone)]
pub struct RollupWriteLock {
    #[cfg(feature = "cache")]
    key: String,
    local: Arc<Mutex<()>>,
    #[cfg(feature = "cache")]
    cache: Option<crate::cache::Cache>,
}

/// 持有写锁的 RAII 守卫；释放时自动解除本地与分布式租约锁。
pub struct WriteLockGuard {
    _local: OwnedMutexGuard<()>,
    #[cfg(feature = "cache")]
    distributed: Option<crate::cache::CacheLock>,
}

impl WriteLockGuard {
    /// 显式释放写锁（异步释放分布式租约，避免 Drop 后台延迟）。
    pub async fn release(self) {
        #[cfg(feature = "cache")]
        if let Some(lock) = self.distributed {
            let _ = lock.release().await;
        }
        drop(self._local);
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
        let distributed = if let Some(cache) = &self.cache {
            Some(acquire_distributed(cache, &self.key, ttl, deadline).await?)
        } else {
            None
        };
        #[cfg(not(feature = "cache"))]
        let _ = ttl;
        Ok(WriteLockGuard {
            _local: local,
            #[cfg(feature = "cache")]
            distributed,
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
                tracing::warn!(error = %error, "rollup distributed lock check failed; falling back to local lock");
                return Err(RollupError::Unavailable(format!(
                    "rollup lock backend error: {error}"
                )));
            }
        }
    }
}

/// 并发按天重算协调器：记录在游标推进之前已经写事务提交的 `(rollup, day)`，供游标与实时刻度跳过。
#[derive(Clone)]
pub struct DoneDays {
    #[cfg(feature = "cache")]
    prefix: String,
    local: Arc<RwLock<BTreeMap<String, BTreeSet<UtcDay>>>>,
    #[cfg(feature = "cache")]
    cache: Option<crate::cache::Cache>,
}

impl DoneDays {
    pub fn new(prefix: &str) -> Self {
        #[cfg(not(feature = "cache"))]
        let _ = prefix;
        Self {
            #[cfg(feature = "cache")]
            prefix: prefix.to_owned(),
            local: Arc::new(RwLock::new(BTreeMap::new())),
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

    /// 在写事务提交后登记已完成的一天。
    pub async fn mark_done(&self, rollup: &str, day: UtcDay) {
        self.local
            .write()
            .entry(rollup.to_owned())
            .or_default()
            .insert(day);
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache {
            let key = self.cache_key(rollup, day);
            let _ = cache.insert_with_ttl(key, &b"1"[..], DONE_DAY_TTL).await;
        }
    }

    /// 检查某张表的某一天是否已由并发工作进程算完。
    pub async fn is_done(&self, rollup: &str, day: UtcDay) -> bool {
        if self
            .local
            .read()
            .get(rollup)
            .is_some_and(|days| days.contains(&day))
        {
            return true;
        }
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache {
            let key = self.cache_key(rollup, day);
            if matches!(cache.get(&key).await, Ok(Some(_))) {
                self.local
                    .write()
                    .entry(rollup.to_owned())
                    .or_default()
                    .insert(day);
                return true;
            }
        }
        false
    }

    /// 清除指定表在某日或全部的完成标记（重新排期按天重算时调用）。
    pub async fn clear_day(&self, rollup: &str, day: UtcDay) {
        if let Some(days) = self.local.write().get_mut(rollup) {
            days.remove(&day);
        }
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache {
            let _ = cache.invalidate(&self.cache_key(rollup, day)).await;
        }
    }

    /// 清空某张表在 `[from, to]` 区间内的完成标记。
    pub async fn clear_range(&self, rollup: &str, from: UtcDay, to: UtcDay) {
        for day in UtcDay::iter_descending(from, to) {
            self.clear_day(rollup, day).await;
        }
    }

    #[cfg(feature = "cache")]
    fn cache_key(&self, rollup: &str, day: UtcDay) -> String {
        format!("rollups:{}done:{rollup}:{day}", self.prefix)
    }
}
