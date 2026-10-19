use crate::{Cache, CacheError, CacheKey};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// [`Cache::try_lock`] 取得的锁，持有者令牌每次随机生成。`release` 只删仍是自己令牌的那一份；
/// 没有 `release` 就被丢弃时在当前 tokio runtime 上补一次释放、不等结果，进程随即退出时可能来不及，最迟到 `ttl` 结束。
#[must_use = "the lock is held until `release` or until its ttl ends"]
pub struct CacheLock {
    cache: Cache,
    key: CacheKey,
    owner: String,
    released: bool,
}

impl Cache {
    /// 不等待：key 上没有未到期的锁时以新令牌占住至多 `ttl` 并返回 `Some`，已被持有时返回 `None`。
    /// Redis 后端是 `SET NX PX`，全集群只有一个持有者，结局是 `Indeterminate` 时读回比对令牌；进程内后端只在本进程内互斥。
    pub async fn try_lock(
        &self,
        key: impl Into<CacheKey>,
        ttl: Duration,
    ) -> Result<Option<CacheLock>, CacheError> {
        let key = key.into();
        let owner = owner_token();
        let held = match self
            .insert_if_absent(key.clone(), owner.as_bytes(), ttl)
            .await
        {
            Err(CacheError::Indeterminate) => self
                .get(&key)
                .await?
                .is_some_and(|value| *value == *owner.as_bytes()),
            written => written?,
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

    /// 锁仍是自己的时删除并返回 `true`；`false` 表示它已到期、被 `invalidate` 删掉或已被别人取得，别人的锁不受影响。
    pub async fn release(mut self) -> Result<bool, CacheError> {
        let removed = self.cache.remove_if_equal(&self.key, &self.owner).await;
        self.released = true;
        removed
    }
}

impl Drop for CacheLock {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        let (cache, key, owner) = (
            self.cache.clone(),
            self.key.clone(),
            std::mem::take(&mut self.owner),
        );
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    if let Err(error) = cache.remove_if_equal(&key, &owner).await {
                        tracing::warn!(%error, "dropped cache lock was not released; it is held until its ttl ends");
                    }
                });
            }
            Err(_) => tracing::warn!("dropped cache lock was not released: no tokio runtime; it is held until its ttl ends"),
        }
    }
}

/// 令牌跨进程也不重复：`RandomState` 每个进程的种子不同，再混入进程号、当前时刻与进程内序号。
fn owner_token() -> String {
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
