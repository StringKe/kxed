mod exclusive;
mod local;

pub(crate) use local::LocalLocks;
#[cfg(test)]
pub(crate) use local::MAX_LOCAL_LOCKS;

use crate::handle::{check_key, clamp, Backend};
use crate::{Cache, CacheError, CacheKey};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) fn lock_ignoring_poison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// [`Cache::try_lock`] 取得的锁，持有者令牌每次随机生成。`release` 只删仍是自己令牌的那一份；没有 `release` 就被丢弃时
/// 进程内后端当场释放，Redis 后端在当前 tokio runtime 上补一次释放、不等结果，进程随即退出时可能来不及，最迟到 `ttl` 结束。
#[must_use = "the lock is held until `release` or until its ttl ends"]
pub struct CacheLock {
    cache: Cache,
    key: CacheKey,
    owner: String,
    released: bool,
}

impl Cache {
    /// 不等待：key 上没有未到期的锁时以新令牌占住至多 `ttl` 并返回 `Some`，已被持有时返回 `None`。锁与缓存值分开存放，
    /// `invalidate`、`invalidate_all`、`time_to_idle` 与容量淘汰都不影响它。Redis 后端是锁 key 上的 `SET NX PX`，全集群
    /// 只有一个持有者，结局是 `Indeterminate` 时读回比对令牌；进程内后端只在本进程内互斥，锁表满时新 key 返回 `Unavailable`。
    pub async fn try_lock(
        &self,
        key: impl Into<CacheKey>,
        ttl: Duration,
    ) -> Result<Option<CacheLock>, CacheError> {
        let (key, ttl) = (key.into(), clamp(ttl));
        check_key(&key)?;
        let owner = owner_token();
        let held = match self.backend() {
            Backend::Local(local) => local.locks.lock(key.clone(), &owner, ttl)?,
            #[cfg(feature = "storage-redis")]
            Backend::Redis(redis) => redis.lock(&key, &owner, ttl).await?,
        };
        Ok(held.then(|| CacheLock {
            cache: self.clone(),
            key,
            owner,
            released: false,
        }))
    }
}

impl CacheLock {
    pub fn key(&self) -> &str {
        &self.key
    }

    /// 锁仍是自己的时删除并返回 `true`；`false` 表示它已到期或已被别人取得，别人的锁不受影响。
    pub async fn release(mut self) -> Result<bool, CacheError> {
        let removed = unlock(&self.cache, &self.key, &self.owner).await;
        self.released = true;
        removed
    }
}

async fn unlock(cache: &Cache, key: &str, owner: &str) -> Result<bool, CacheError> {
    match cache.backend() {
        Backend::Local(local) => Ok(local.locks.unlock(key, owner)),
        #[cfg(feature = "storage-redis")]
        Backend::Redis(redis) => redis.unlock(key, owner).await,
    }
}

impl Drop for CacheLock {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        let owner = std::mem::take(&mut self.owner);
        match self.cache.backend() {
            Backend::Local(local) => {
                local.locks.unlock(&self.key, &owner);
            }
            #[cfg(feature = "storage-redis")]
            Backend::Redis(_) => release_later(self.cache.clone(), self.key.clone(), owner),
        }
    }
}

#[cfg(feature = "storage-redis")]
fn release_later(cache: Cache, key: CacheKey, owner: String) {
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => {
            runtime.spawn(async move {
                if let Err(error) = unlock(&cache, &key, &owner).await {
                    tracing::warn!(%error, "dropped cache lock was not released; it is held until its ttl ends");
                }
            });
        }
        Err(_) => tracing::warn!(
            "dropped cache lock was not released: no tokio runtime; it is held until its ttl ends"
        ),
    }
}

/// 令牌跨进程也不重复：`RandomState` 每个进程的种子不同，再混入进程号、当前时刻与进程内序号。
pub(crate) fn owner_token() -> String {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let word = |salt: u8| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u8(salt);
        hasher.write_u32(std::process::id());
        hasher.write_u128(nanos);
        hasher.write_u64(sequence);
        hasher.finish()
    };
    format!("{:016x}{:016x}{sequence:x}", word(0), word(1))
}
