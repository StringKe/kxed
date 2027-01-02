mod block;
mod exclusive;
mod local;
mod renewal;

pub use renewal::CacheLockRenewal;

pub(crate) use local::LocalLocks;
#[cfg(test)]
pub(crate) use local::MAX_LOCAL_LOCKS;

use crate::cache::handle::{Backend, check_key, clamp};
use crate::cache::{Cache, CacheError, CacheKey};
pub(crate) use crate::sync::lock_ignoring_poison;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// [`Cache::try_lock`] 获取的租约互斥锁；`release` 仅删除令牌匹配的锁，未显式释放即丢弃时自动触发释放或随 `ttl` 到期释放。
#[must_use = "the lock is held until `release` or until its ttl ends"]
pub struct CacheLock {
    cache: Cache,
    key: CacheKey,
    owner: String,
    released: bool,
}

impl Cache {
    /// 非阻塞尝试加锁：`key` 未被持有时写入随机持有者令牌至多 `ttl` 并返回 `Some`，已被持有返回 `None`；锁与普通缓存值隔离存储。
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
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => Box::pin(redis.lock(&key, &owner, ttl)).await?,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => Box::pin(sql.lock(&key, &owner, ttl)).await?,
            Backend::Custom(custom) => custom.lock(key.clone(), &owner, ttl).await?,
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

    /// 返回本租约持有的随机唯一令牌。
    pub fn token(&self) -> &str {
        &self.owner
    }

    /// 锁仍归当前持有者且未过期时原子延长租约至 `ttl` 并返回 `true`；已过期或已被他人接管返回 `false`，不改动他人的锁。
    pub async fn renew(&self, ttl: Duration) -> Result<bool, CacheError> {
        if self.released {
            return Ok(false);
        }
        renew_lock(&self.cache, &self.key, &self.owner, clamp(ttl)).await
    }

    /// 锁仍是自己的时删除并返回 `true`；`false` 表示它已到期或已被别人取得，别人的锁不受影响。
    pub async fn release(mut self) -> Result<bool, CacheError> {
        let removed = unlock(&self.cache, &self.key, &self.owner).await;
        self.released = true;
        removed
    }
}

pub(super) async fn renew_lock(
    cache: &Cache,
    key: &str,
    owner: &str,
    ttl: Duration,
) -> Result<bool, CacheError> {
    match cache.backend() {
        Backend::Local(local) => Ok(local.locks.renew(key, owner, ttl)),
        #[cfg(feature = "cache-redis")]
        Backend::Redis(redis) => Box::pin(redis.renew(key, owner, ttl)).await,
        #[cfg(feature = "cache-sql")]
        Backend::Sql(sql) => Box::pin(sql.renew(key, owner, ttl)).await,
        Backend::Custom(custom) => custom.renew(key, owner, ttl).await,
    }
}

async fn unlock(cache: &Cache, key: &str, owner: &str) -> Result<bool, CacheError> {
    match cache.backend() {
        Backend::Local(local) => Ok(local.locks.unlock(key, owner)),
        #[cfg(feature = "cache-redis")]
        Backend::Redis(redis) => Box::pin(redis.unlock(key, owner)).await,
        #[cfg(feature = "cache-sql")]
        Backend::Sql(sql) => Box::pin(sql.unlock(key, owner)).await,
        Backend::Custom(custom) => custom.unlock(key, owner).await,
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
            #[cfg(feature = "cache-redis")]
            Backend::Redis(_) => release_later(self.cache.clone(), self.key.clone(), owner),
            #[cfg(feature = "cache-sql")]
            Backend::Sql(_) => release_later(self.cache.clone(), self.key.clone(), owner),
            Backend::Custom(_) => release_later(self.cache.clone(), self.key.clone(), owner),
        }
    }
}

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
