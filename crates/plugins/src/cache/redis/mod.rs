//! Redis 缓存后端：值 key 携带代次（`invalidate_all` 仅递增代次，前序代次按 TTL 自然淘汰），互斥锁与有序集合独立存储。

mod cas;
mod format;
mod lock;
mod outcome;
pub(crate) mod script;
mod sorted;
mod touch;

use crate::cache::lock::lock_ignoring_poison;
use crate::cache::{CacheError, CacheValue};
use crate::redis::RedisPool;
use crate::redis::escape_hash_tag;
use crate::redis::fred::prelude::{Error, Expiration, KeysInterface, SetOptions};
use format::{HEADER, Stored};
use outcome::not_a_counter;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(crate) struct RedisCache {
    pub(super) inner: Arc<Inner>,
}

pub(super) struct Inner {
    pub(super) pool: RedisPool,
    pub(super) prefix: String,
    pub(super) expire: Expire,
    pub(super) max_value_bytes: usize,
    pub(super) refresh: Duration,
    pub(super) generation: Mutex<Option<(i64, Instant)>>,
    pub(super) last_warn: Mutex<Option<Instant>>,
    pub(super) unknown_format: Arc<AtomicU64>,
}

/// 共享 Redis 不允许无界写入，构造方保证两项至少配置其一。
#[derive(Clone, Copy)]
pub(crate) struct Expire {
    pub(crate) live: Option<Duration>,
    pub(crate) idle: Option<Duration>,
}

impl Expire {
    /// 写入时的初始毫秒 TTL：两项同设时取较短者。
    fn initial(self) -> u64 {
        [self.live, self.idle]
            .into_iter()
            .flatten()
            .map(millis)
            .min()
            .unwrap_or(u64::MAX)
    }

    fn deadline(self, now: u64) -> u64 {
        self.live
            .map_or(u64::MAX, |live| now.saturating_add(millis(live)))
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

use kxed_utils::time::now_unix_ms_u64 as now_ms;

fn px(milliseconds: u64) -> i64 {
    i64::try_from(milliseconds.max(1)).unwrap_or(i64::MAX)
}

fn cache_prefix(prefix: &str) -> String {
    format!("kxed:cache:{}:", escape_hash_tag(prefix))
}

impl RedisCache {
    pub(crate) fn new(
        pool: RedisPool,
        prefix: &str,
        expire: Expire,
        max_value_bytes: u64,
        refresh: Duration,
        unknown_format: Arc<AtomicU64>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                pool,
                prefix: cache_prefix(prefix),
                expire,
                max_value_bytes: usize::try_from(max_value_bytes).unwrap_or(usize::MAX),
                refresh,
                generation: Mutex::new(None),
                last_warn: Mutex::new(None),
                unknown_format,
            }),
        }
    }

    pub(crate) async fn get(&self, key: &str) -> Result<Option<CacheValue>, CacheError> {
        let inner = &self.inner;
        let key = self.value_key(key).await?;
        // 多取一字节：超出本进程上限的值按未命中处理，避免整条读入内存。
        let limit = inner.max_value_bytes.saturating_add(HEADER);
        let bytes: Option<Vec<u8>> = inner
            .pool
            .getrange(key.as_str(), 0, limit)
            .await
            .map_err(|error| self.unavailable(error))?;
        let Some(bytes) = bytes.filter(|bytes| bytes.len() <= limit) else {
            return Ok(None);
        };
        let (deadline, value) = match format::decode(&bytes) {
            Stored::Value { deadline, value } => (deadline, value),
            Stored::Absent => return Ok(None),
            Stored::Unknown => {
                inner.unknown_format.fetch_add(1, Ordering::Relaxed);
                return Ok(None);
            }
        };
        let remaining = deadline.saturating_sub(now_ms());
        if remaining == 0 {
            return Ok(None);
        }
        if let Some(idle) = inner.expire.idle {
            let extend = px(millis(idle).min(remaining));
            let _: i64 = inner
                .pool
                .pexpire(key.as_str(), extend, None)
                .await
                .map_err(|error| self.unavailable(error))?;
        }
        Ok(Some(CacheValue::from(value)))
    }

    /// `ttl` 替代 `time_to_live` 作为本条记录的绝对期限，`time_to_idle` 照常生效。
    pub(crate) async fn insert(
        &self,
        key: &str,
        value: &[u8],
        ttl: Option<Duration>,
    ) -> Result<(), CacheError> {
        let key = self.value_key(key).await?;
        if value.len() > self.inner.max_value_bytes {
            let _: i64 = self
                .inner
                .pool
                .del(key.as_str())
                .await
                .map_err(|error| self.unavailable(error))?;
            return Err(CacheError::ValueTooLarge);
        }
        self.write(&key, value, ttl, None)
            .await
            .map(drop)
            .map_err(|error| self.unavailable(error))
    }

    pub(crate) async fn insert_if_absent(
        &self,
        key: &str,
        value: &[u8],
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        let key = self.value_key(key).await?;
        if value.len() > self.inner.max_value_bytes {
            return Err(CacheError::ValueTooLarge);
        }
        self.write(&key, value, Some(ttl), Some(SetOptions::NX))
            .await
            .map_err(|error| self.unsettled(error))
    }

    /// `SET NX` 未写入时服务端回 nil，写入成功回 `OK`。
    async fn write(
        &self,
        key: &str,
        value: &[u8],
        ttl: Option<Duration>,
        options: Option<SetOptions>,
    ) -> Result<bool, Error> {
        let mut expire = self.inner.expire;
        if ttl.is_some() {
            expire.live = ttl;
        }
        let stored = format::encode(expire.deadline(now_ms()), value);
        let expiration = Some(Expiration::PX(px(expire.initial())));
        let reply: Option<String> = self
            .inner
            .pool
            .set(key, stored.as_slice(), expiration, options, false)
            .await?;
        Ok(reply.is_some())
    }

    /// 通过单键原子 Lua 脚本执行 `SET NX PX` + `INCRBY` + `GET`，单次 RTT 保证初始 TTL 与 64 位精确累加且在 Cluster 重定向下安全路由。
    pub(crate) async fn increment(
        &self,
        key: &str,
        delta: i64,
        ttl: Duration,
    ) -> Result<i64, CacheError> {
        let key = self.value_key(key).await?;
        let args = vec![delta.to_string(), px(millis(ttl)).to_string()];
        match script::INCREMENT
            .eval::<_, String, _, _>(&self.inner.pool, vec![key], args)
            .await
        {
            Ok(raw) => raw.parse::<i64>().map_err(|_| CacheError::NotACounter),
            Err(error) if not_a_counter(error.details()) => Err(CacheError::NotACounter),
            Err(error) => Err(self.unsettled(error)),
        }
    }

    pub(crate) async fn invalidate(&self, key: &str) -> Result<(), CacheError> {
        let key = self.value_key(key).await?;
        let _: i64 = self
            .inner
            .pool
            .del(key.as_str())
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(())
    }

    pub(crate) async fn remove_if_equal(
        &self,
        key: &str,
        expected: &str,
    ) -> Result<bool, CacheError> {
        let key = self.value_key(key).await?;
        script::REMOVE_IF_EQUAL
            .delete_if_equal(&self.inner.pool, key, expected)
            .await
            .map_err(|error| self.unavailable(error))
    }

    pub(crate) async fn invalidate_all(&self) -> Result<(), CacheError> {
        let next: i64 = self
            .inner
            .pool
            .incr(self.generation_key())
            .await
            .map_err(|error| self.unavailable(error))?;
        *lock_ignoring_poison(&self.inner.generation) = Some((next, Instant::now()));
        Ok(())
    }

    fn generation_key(&self) -> String {
        format!("{}gen", self.inner.prefix)
    }

    async fn value_key(&self, key: &str) -> Result<String, CacheError> {
        let generation = self.generation().await?;
        Ok(format!("{}{generation}:{key}", self.inner.prefix))
    }

    async fn generation(&self) -> Result<i64, CacheError> {
        if let Some((value, fetched)) = *lock_ignoring_poison(&self.inner.generation) {
            if fetched.elapsed() < self.inner.refresh {
                return Ok(value);
            }
        }
        let fetched: Option<i64> = self
            .inner
            .pool
            .get(self.generation_key())
            .await
            .map_err(|error| self.unavailable(error))?;
        let value = fetched.unwrap_or(0);
        *lock_ignoring_poison(&self.inner.generation) = Some((value, Instant::now()));
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redis::fred::util::redis_keyslot;
    use std::collections::BTreeSet;

    #[test]
    fn cache_prefix_escapes_braces_so_keys_distribute_across_cluster_slots() {
        assert_eq!(cache_prefix("default"), "kxed:cache:default:");
        let escaped = cache_prefix("{team}");
        assert_eq!(escaped, "kxed:cache:%7Bteam%7D:");
        assert!(!escaped.contains('{') && !escaped.contains('}'));

        let slots: BTreeSet<u16> = (0..64)
            .map(|i| redis_keyslot(format!("{escaped}0:user:{i}").as_bytes()))
            .collect();
        assert!(
            slots.len() > 16,
            "escaped prefix must not pin keys to one slot: {slots:?}"
        );
    }
}
