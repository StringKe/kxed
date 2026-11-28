use crate::cache::{Cache, CacheError, CacheKey};
use std::future::Future;
use std::time::Duration;

impl Cache {
    /// 在互斥锁保护下执行 `work`：未抢到锁时跳过执行并返回 `Ok(None)`，抢到锁时无论返回、错误、panic 或取消均自动释放锁。
    pub async fn run_exclusive<T, E, F, Fut>(
        &self,
        key: impl Into<CacheKey>,
        ttl: Duration,
        work: F,
    ) -> Result<Option<T>, E>
    where
        E: From<CacheError>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        let Some(lock) = self.try_lock(key, ttl).await? else {
            return Ok(None);
        };
        let outcome = work().await;
        match lock.release().await {
            Ok(true) => {}
            Ok(false) => tracing::warn!(
                "cache: the run_exclusive lock ended before the work finished; another caller may have run it concurrently"
            ),
            Err(error) => tracing::warn!(
                %error,
                "cache: run_exclusive could not release its lock; it is held until its ttl ends"
            ),
        }
        outcome.map(Some)
    }
}
