use crate::cache::{CacheError, CacheKey, CacheLocality, CacheUsage, CacheValue};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

/// [`CacheBackend`] 异步方法返回类型。
pub type CacheFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 缓存、租约锁与有序集合的统一后端契约，供自定义存储实现经 [`CachePlugin::with_backend`](crate::cache::CachePlugin::with_backend) 或 [`Cache::from_backend`](crate::cache::Cache::from_backend) 注入。
pub trait CacheBackend: Send + Sync + 'static {
    /// 声明该后端的进程可见性；自定义后端默认视为跨进程共享（[`CacheLocality::Shared`]）。
    fn locality(&self) -> CacheLocality {
        CacheLocality::Shared
    }

    fn get<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<Option<CacheValue>, CacheError>>;

    fn insert<'a>(
        &'a self,
        key: CacheKey,
        value: CacheValue,
        ttl: Option<Duration>,
    ) -> CacheFuture<'a, Result<(), CacheError>>;

    fn insert_if_absent<'a>(
        &'a self,
        key: CacheKey,
        value: CacheValue,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>>;

    fn increment<'a>(
        &'a self,
        key: CacheKey,
        delta: i64,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<i64, CacheError>>;

    fn touch<'a>(
        &'a self,
        key: &'a str,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>>;

    fn invalidate<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<(), CacheError>>;

    fn remove_if_equal<'a>(
        &'a self,
        key: &'a str,
        expected: &'a [u8],
    ) -> CacheFuture<'a, Result<bool, CacheError>>;

    fn compare_and_swap<'a>(
        &'a self,
        key: CacheKey,
        expected: Option<&'a [u8]>,
        new: CacheValue,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>>;

    fn invalidate_all(&self) -> CacheFuture<'_, Result<(), CacheError>>;

    fn memory_usage(&self) -> CacheFuture<'_, Option<CacheUsage>> {
        Box::pin(std::future::ready(None))
    }

    fn lock<'a>(
        &'a self,
        key: CacheKey,
        owner: &'a str,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>>;

    fn renew<'a>(
        &'a self,
        key: &'a str,
        owner: &'a str,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>>;

    fn unlock<'a>(
        &'a self,
        key: &'a str,
        owner: &'a str,
    ) -> CacheFuture<'a, Result<bool, CacheError>>;

    fn sorted_add<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
        score: i64,
    ) -> CacheFuture<'a, Result<(), CacheError>>;

    fn sorted_incr<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
        delta: i64,
    ) -> CacheFuture<'a, Result<i64, CacheError>>;

    fn sorted_top<'a>(
        &'a self,
        key: &'a str,
        n: usize,
    ) -> CacheFuture<'a, Result<Vec<(String, i64)>, CacheError>>;

    fn sorted_rank<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
    ) -> CacheFuture<'a, Result<Option<usize>, CacheError>>;

    fn sorted_score<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
    ) -> CacheFuture<'a, Result<Option<i64>, CacheError>>;

    fn sorted_remove<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
    ) -> CacheFuture<'a, Result<bool, CacheError>>;

    fn sorted_expire<'a>(
        &'a self,
        key: &'a str,
        ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>>;

    fn sorted_clear<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<(), CacheError>>;

    fn sorted_len<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<u64, CacheError>>;

    fn sorted_range<'a>(
        &'a self,
        key: &'a str,
        offset: usize,
        limit: usize,
    ) -> CacheFuture<'a, Result<Vec<(String, i64)>, CacheError>>;

    fn sorted_add_many<'a>(
        &'a self,
        key: &'a str,
        entries: &'a [(String, i64)],
    ) -> CacheFuture<'a, Result<(), CacheError>>;

    fn sorted_replace_all<'a>(
        &'a self,
        key: &'a str,
        entries: &'a [(String, i64)],
        ttl: Option<Duration>,
    ) -> CacheFuture<'a, Result<(), CacheError>>;

    #[allow(clippy::type_complexity)]
    fn sorted_around<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
        radius: usize,
    ) -> CacheFuture<'a, Result<Option<Vec<(u64, String, i64)>>, CacheError>>;
}
