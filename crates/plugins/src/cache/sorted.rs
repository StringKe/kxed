//! 有序集合句柄：Redis 后端使用有序集合命令，进程内后端在内存中按分数排序；键不带代次，需调用 [`SortedSet::clear`] 单独清空。

use crate::cache::handle::Backend;
use crate::cache::{Cache, CacheError};
use std::time::Duration;

/// 一个有序集合的句柄。成员是字符串，分数是 `i64`；Redis 以双精度存储，`i64` 范围内精确。
#[derive(Clone)]
pub struct SortedSet {
    cache: Cache,
    key: String,
}

impl Cache {
    /// 名字直接成为 key 的一段。
    pub fn sorted(&self, name: &str) -> SortedSet {
        self.sorted_in("", name)
    }

    /// 同一 `group` 的集合在 Redis Cluster 上落在同一 slot；key 是 `z:{<group>}:<name>`。
    pub fn sorted_in(&self, group: &str, name: &str) -> SortedSet {
        SortedSet {
            cache: self.clone(),
            key: match group {
                "" => name.to_owned(),
                group => format!("{{{group}}}:{name}"),
            },
        }
    }
}

impl SortedSet {
    /// 写入或改掉一个成员的分数。
    pub async fn add(&self, member: &str, score: i64) -> Result<(), CacheError> {
        self.cache.sorted_add(&self.key, member, score).await
    }

    /// 累加一个成员的分数并返回新值；成员不存在时从 0 开始。
    pub async fn incr(&self, member: &str, delta: i64) -> Result<i64, CacheError> {
        self.cache.sorted_incr(&self.key, member, delta).await
    }

    /// 分数从高到低的前 `n` 个成员；同分按成员名升序。
    pub async fn top(&self, n: usize) -> Result<Vec<(String, i64)>, CacheError> {
        self.cache.sorted_top(&self.key, n).await
    }

    /// 从高到低的排名，0 起；成员不存在时为 `None`。
    pub async fn rank(&self, member: &str) -> Result<Option<usize>, CacheError> {
        self.cache.sorted_rank(&self.key, member).await
    }

    pub async fn score(&self, member: &str) -> Result<Option<i64>, CacheError> {
        self.cache.sorted_score(&self.key, member).await
    }

    /// 删除一个成员，返回它原本是否在集合里。
    pub async fn remove(&self, member: &str) -> Result<bool, CacheError> {
        self.cache.sorted_remove(&self.key, member).await
    }

    /// 整个集合的绝对期限改为 `ttl`，返回集合是否存在。
    pub async fn expire(&self, ttl: Duration) -> Result<bool, CacheError> {
        self.cache.sorted_expire(&self.key, ttl).await
    }

    /// 清掉整个集合；进程内后端立即释放，Redis 后端一条 `DEL`。
    pub async fn clear(&self) -> Result<(), CacheError> {
        self.cache.sorted_clear(&self.key).await
    }

    /// 集合中当前的成员总数。
    pub async fn len(&self) -> Result<u64, CacheError> {
        self.cache.sorted_len(&self.key).await
    }

    /// 集合是否为空。
    pub async fn is_empty(&self) -> Result<bool, CacheError> {
        Ok(self.len().await? == 0)
    }

    /// 按分数从高到低、同分按成员名升序的分页切片；`offset` 为 0 起偏移，`limit` 为最多返回条数。
    pub async fn range(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<(String, i64)>, CacheError> {
        self.cache.sorted_range(&self.key, offset, limit).await
    }

    /// 批量写入或更新多个成员的分数；重复成员以后出现者为准。
    pub async fn add_many(&self, entries: &[(String, i64)]) -> Result<(), CacheError> {
        self.cache.sorted_add_many(&self.key, entries).await
    }

    /// 原子或事务重建整个集合并可选设置绝对期限；`entries` 为空时清空集合，`ttl` 为 `None` 时清除原有期限。
    pub async fn replace_all(
        &self,
        entries: &[(String, i64)],
        ttl: Option<Duration>,
    ) -> Result<(), CacheError> {
        self.cache.sorted_replace_all(&self.key, entries, ttl).await
    }

    /// 定位 `member` 及其前后各 `radius` 名成员，返回 1 起排名 `(rank, member, score)`；成员不存在时为 `None`。
    #[allow(clippy::type_complexity)]
    pub async fn around(
        &self,
        member: &str,
        radius: usize,
    ) -> Result<Option<Vec<(u64, String, i64)>>, CacheError> {
        self.cache.sorted_around(&self.key, member, radius).await
    }
}

impl Cache {
    pub(crate) async fn sorted_add(
        &self,
        key: &str,
        member: &str,
        score: i64,
    ) -> Result<(), CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_add(key, member, score),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_add(key, member, score).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_add(key, member, score).await,
            Backend::Custom(custom) => custom.sorted_add(key, member, score).await,
        }
    }

    pub(crate) async fn sorted_incr(
        &self,
        key: &str,
        member: &str,
        delta: i64,
    ) -> Result<i64, CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_incr(key, member, delta),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_incr(key, member, delta).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_incr(key, member, delta).await,
            Backend::Custom(custom) => custom.sorted_incr(key, member, delta).await,
        }
    }

    pub(crate) async fn sorted_top(
        &self,
        key: &str,
        n: usize,
    ) -> Result<Vec<(String, i64)>, CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_top(key, n),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_top(key, n).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_top(key, n).await,
            Backend::Custom(custom) => custom.sorted_top(key, n).await,
        }
    }

    pub(crate) async fn sorted_rank(
        &self,
        key: &str,
        member: &str,
    ) -> Result<Option<usize>, CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_rank(key, member),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_rank(key, member).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_rank(key, member).await,
            Backend::Custom(custom) => custom.sorted_rank(key, member).await,
        }
    }

    pub(crate) async fn sorted_score(
        &self,
        key: &str,
        member: &str,
    ) -> Result<Option<i64>, CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_score(key, member),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_score(key, member).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_score(key, member).await,
            Backend::Custom(custom) => custom.sorted_score(key, member).await,
        }
    }

    pub(crate) async fn sorted_remove(&self, key: &str, member: &str) -> Result<bool, CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_remove(key, member),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_remove(key, member).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_remove(key, member).await,
            Backend::Custom(custom) => custom.sorted_remove(key, member).await,
        }
    }

    pub(crate) async fn sorted_expire(&self, key: &str, ttl: Duration) -> Result<bool, CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_expire(key, ttl),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_expire(key, ttl).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_expire(key, ttl).await,
            Backend::Custom(custom) => custom.sorted_expire(key, ttl).await,
        }
    }

    pub(crate) async fn sorted_clear(&self, key: &str) -> Result<(), CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_clear(key),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_clear(key).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_clear(key).await,
            Backend::Custom(custom) => custom.sorted_clear(key).await,
        }
    }

    pub(crate) async fn sorted_len(&self, key: &str) -> Result<u64, CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_len(key),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_len(key).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_len(key).await,
            Backend::Custom(custom) => custom.sorted_len(key).await,
        }
    }

    pub(crate) async fn sorted_range(
        &self,
        key: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<(String, i64)>, CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_range(key, offset, limit),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_range(key, offset, limit).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_range(key, offset, limit).await,
            Backend::Custom(custom) => custom.sorted_range(key, offset, limit).await,
        }
    }

    pub(crate) async fn sorted_add_many(
        &self,
        key: &str,
        entries: &[(String, i64)],
    ) -> Result<(), CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_add_many(key, entries),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_add_many(key, entries).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_add_many(key, entries).await,
            Backend::Custom(custom) => custom.sorted_add_many(key, entries).await,
        }
    }

    pub(crate) async fn sorted_replace_all(
        &self,
        key: &str,
        entries: &[(String, i64)],
        ttl: Option<Duration>,
    ) -> Result<(), CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_replace_all(key, entries, ttl),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_replace_all(key, entries, ttl).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_replace_all(key, entries, ttl).await,
            Backend::Custom(custom) => custom.sorted_replace_all(key, entries, ttl).await,
        }
    }

    #[allow(clippy::type_complexity)]
    pub(crate) async fn sorted_around(
        &self,
        key: &str,
        member: &str,
        radius: usize,
    ) -> Result<Option<Vec<(u64, String, i64)>>, CacheError> {
        crate::cache::handle::check_key(key)?;
        match self.backend() {
            Backend::Local(local) => local.sorted_around(key, member, radius),
            #[cfg(feature = "cache-redis")]
            Backend::Redis(redis) => redis.sorted_around(key, member, radius).await,
            #[cfg(feature = "cache-sql")]
            Backend::Sql(sql) => sql.sorted_around(key, member, radius).await,
            Backend::Custom(custom) => custom.sorted_around(key, member, radius).await,
        }
    }
}
