use crate::{Cache, CacheError, CacheKey};
use std::future::Future;
use std::time::Duration;

impl Cache {
    /// 同一个 key 同一时刻只跑一份 `work`（Laravel 的 `Cache::lock(..)->get(fn)`）：取不到锁时返回 `Ok(None)`，不调用 `work`；
    /// 取到时运行 `work`，释放锁后返回 `Some` 包着的结果。`work` 返回 `Err`、panic 或被取消时锁同样释放；释放失败或锁在
    /// `work` 结束前已到期只写一条 warn，不改写 `work` 的结果，锁最迟到 `ttl` 结束。`ttl` 取 `work` 的最长耗时。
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
