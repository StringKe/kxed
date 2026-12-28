//! 有序集合：键格式为 `kxed:cache:<prefix>:z:<group>:<name>`，不携带代次，由 `clear` 单独清空；分数以双精度存储，`i64` 范围内精确。

use super::{RedisCache, millis, px, script};
use crate::cache::CacheError;
use crate::redis::fred::prelude::{KeysInterface, SortedSetsInterface};
use crate::redis::fred::types::Value;
use std::collections::HashMap;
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

    pub(crate) async fn sorted_len(&self, key: &str) -> Result<u64, CacheError> {
        let key = self.sorted_key(key);
        self.inner
            .pool
            .zcard(key)
            .await
            .map_err(|error| self.unavailable(error))
    }

    pub(crate) async fn sorted_range(
        &self,
        key: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<(String, i64)>, CacheError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Ok(start) = i64::try_from(offset) else {
            return Ok(Vec::new());
        };
        let stop =
            i64::try_from(offset.saturating_add(limit).saturating_sub(1)).unwrap_or(i64::MAX);
        let key = self.sorted_key(key);
        let ranked: Vec<(String, f64)> = self
            .inner
            .pool
            .zrevrange(key, start, stop, true)
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(ranked
            .into_iter()
            .map(|(member, score)| (member, score as i64))
            .collect())
    }

    pub(crate) async fn sorted_add_many(
        &self,
        key: &str,
        entries: &[(String, i64)],
    ) -> Result<(), CacheError> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut dedup: HashMap<&str, i64> = HashMap::with_capacity(entries.len());
        for (member, score) in entries {
            dedup.insert(member.as_str(), *score);
        }
        let key = self.sorted_key(key);
        let pairs: Vec<(f64, String)> = dedup
            .into_iter()
            .map(|(member, score)| (score as f64, member.to_owned()))
            .collect();
        for chunk in pairs.chunks(1000) {
            let _: i64 = self
                .inner
                .pool
                .zadd(key.as_str(), None, None, false, false, chunk.to_vec())
                .await
                .map_err(|error| self.unavailable(error))?;
        }
        Ok(())
    }

    pub(crate) async fn sorted_replace_all(
        &self,
        key: &str,
        entries: &[(String, i64)],
        ttl: Option<Duration>,
    ) -> Result<(), CacheError> {
        if entries.is_empty() {
            return self.sorted_clear(key).await;
        }
        let mut dedup: HashMap<&str, i64> = HashMap::with_capacity(entries.len());
        for (member, score) in entries {
            dedup.insert(member.as_str(), *score);
        }
        let key = self.sorted_key(key);
        let mut args = Vec::with_capacity(1 + dedup.len() * 2);
        args.push(
            ttl.map(|d| px(millis(d)).to_string())
                .unwrap_or_else(|| "0".to_owned()),
        );
        for (member, score) in dedup {
            args.push(score.to_string());
            args.push(member.to_owned());
        }
        let _: i64 = script::SORTED_REPLACE_ALL
            .eval(&self.inner.pool, vec![key], args)
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    pub(crate) async fn sorted_around(
        &self,
        key: &str,
        member: &str,
        radius: usize,
    ) -> Result<Option<Vec<(u64, String, i64)>>, CacheError> {
        let key = self.sorted_key(key);
        // Lua 5.1 number 为 IEEE-754 双精度，限制半径避免 `rank + radius` 精度丢失。
        let clamped_radius = (radius as u64).min(1u64 << 50);
        let value: Value = script::SORTED_AROUND
            .eval(
                &self.inner.pool,
                vec![key],
                vec![member.to_owned(), clamped_radius.to_string()],
            )
            .await
            .map_err(|error| self.unavailable(error))?;
        match value {
            Value::Null => Ok(None),
            Value::Array(mut parts) if parts.len() == 2 => {
                let items_val = parts.pop().unwrap();
                let start_val = parts.pop().unwrap();
                let start = start_val.as_u64().ok_or(CacheError::Unavailable)?;
                let raw_items = match items_val {
                    Value::Array(arr) => arr,
                    _ => return Err(CacheError::Unavailable),
                };
                let mut out = Vec::with_capacity(raw_items.len() / 2);
                let mut iter = raw_items.into_iter();
                let mut idx = 0u64;
                while let (Some(member_val), Some(score_val)) = (iter.next(), iter.next()) {
                    let m = member_val.into_string().ok_or(CacheError::Unavailable)?;
                    let s = score_val.as_f64().ok_or(CacheError::Unavailable)? as i64;
                    out.push((start + idx + 1, m, s));
                    idx += 1;
                }
                Ok(Some(out))
            }
            _ => Err(CacheError::Unavailable),
        }
    }
}
