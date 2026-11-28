use super::CacheLock;
use crate::cache::handle::check_key;
use crate::cache::{Cache, CacheError, CacheKey};
use std::time::Duration;
use tokio::time::Instant;

/// 取不到锁时两次尝试的间隔：进程内与 Redis 后端都没有释放通知，只能轮询；取锁是一条命令，50ms 不构成负载。
const POLL: Duration = Duration::from_millis(50);

impl Cache {
    /// 轮询等待获取互斥锁：每 50ms 重试一次直至 `wait` 耗尽，超时未获锁返回 [`CacheError::LockTimeout`]，后端自身错误立即返回。
    pub async fn block(
        &self,
        key: impl Into<CacheKey>,
        ttl: Duration,
        wait: Duration,
    ) -> Result<CacheLock, CacheError> {
        let key = key.into();
        let deadline = Instant::now().checked_add(wait);
        loop {
            if let Some(lock) = self.try_lock(key.clone(), ttl).await? {
                return Ok(lock);
            }
            let pause = match deadline {
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(CacheError::LockTimeout);
                    }
                    left.min(POLL)
                }
                None => POLL,
            };
            tokio::time::sleep(pause).await;
        }
    }

    /// 用 [`CacheLock::into_owner`] 导出的令牌重建锁句柄以供跨上下文释放；令牌失配或锁已过期时 `release` 返回 `false`。
    pub fn restore_lock(
        &self,
        key: impl Into<CacheKey>,
        owner: impl Into<String>,
    ) -> Result<CacheLock, CacheError> {
        let key = key.into();
        check_key(&key)?;
        Ok(CacheLock {
            cache: self.clone(),
            key,
            owner: owner.into(),
            released: false,
        })
    }
}

impl CacheLock {
    /// 交出持有者令牌并解除当前句柄的自动释放，锁保持持有直至经 [`Cache::restore_lock`] 释放或 `ttl` 到期。
    pub fn into_owner(mut self) -> String {
        self.released = true;
        std::mem::take(&mut self.owner)
    }
}
