//! 有序集合：键格式为 `kxed:cache:<prefix>:z:<group>:<name>`，不携带代次，由 `clear` 单独清空；分数以双精度存储，`i64` 范围内精确。

use super::{millis, px, RedisCache};
use crate::cache::CacheError;
use crate::redis::fred::prelude::{KeysInterface, SortedSetsInterface};
use std::time::Duration;

impl RedisCache {
    fn sorted_key(&self, key: &str) -> String {
        format!("{}z:{key}", self.inner.prefix)
    }

    pub(crate) async fn sorted_add(
        &self,
        key: &str,
        member: &str,
        score: i64,
    ) -> Result<(), CacheError> {
        let key = self.sorted_key(key);
        let _: i64 = self
            .inner
            .pool
            .zadd(
                key,
                None,
                None,
                false,
                false,
                vec![(score as f64, member.to_owned())],
            )
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(())
    }

    pub(crate) async fn sorted_incr(
        &self,
        key: &str,
        member: &str,
        delta: i64,
    ) -> Result<i64, CacheError> {
        let key = self.sorted_key(key);
        let score: f64 = self
            .inner
            .pool
            .zincrby(key, delta as f64, member.to_owned())
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(score as i64)
    }

    pub(crate) async fn sorted_top(
        &self,
        key: &str,
        n: usize,
    ) -> Result<Vec<(String, i64)>, CacheError> {
        let key = self.sorted_key(key);
        let stop = i64::try_from(n.saturating_sub(1)).unwrap_or(i64::MAX);
        let ranked: Vec<(String, f64)> = self
            .inner
            .pool
            .zrevrange(key, 0, stop, true)
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(ranked
            .into_iter()
            .map(|(member, score)| (member, score as i64))
            .collect())
    }

    pub(crate) async fn sorted_rank(
        &self,
        key: &str,
        member: &str,
    ) -> Result<Option<usize>, CacheError> {
        let key = self.sorted_key(key);
        let rank: Option<usize> = self
            .inner
            .pool
            .zrevrank(key, member.to_owned(), false)
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(rank)
    }

    pub(crate) async fn sorted_score(
        &self,
        key: &str,
        member: &str,
    ) -> Result<Option<i64>, CacheError> {
        let key = self.sorted_key(key);
        let score: Option<f64> = self
            .inner
            .pool
            .zscore(key, member.to_owned())
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(score.map(|score| score as i64))
    }

    pub(crate) async fn sorted_remove(&self, key: &str, member: &str) -> Result<bool, CacheError> {
        let key = self.sorted_key(key);
        let removed: i64 = self
            .inner
            .pool
            .zrem(key, member.to_owned())
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(removed > 0)
    }

    pub(crate) async fn sorted_expire(&self, key: &str, ttl: Duration) -> Result<bool, CacheError> {
        let key = self.sorted_key(key);
        self.inner
            .pool
            .pexpire(key, px(millis(ttl)), None)
            .await
            .map_err(|error| self.unavailable(error))
    }

    pub(crate) async fn sorted_clear(&self, key: &str) -> Result<(), CacheError> {
        let key = self.sorted_key(key);
        let _: i64 = self
            .inner
            .pool
            .del(key)
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(())
    }
}
