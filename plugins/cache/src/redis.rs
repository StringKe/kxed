//! Redis 存储格式见 README「Redis 后端」：值 key 带 generation，`invalidate_all` 只 `INCR` generation，
//! 旧代 key 靠过期自然消失，不 SCAN、不用 hash tag。

use crate::{CacheError, CacheValue};
use kxed_plugin_redis::fred::prelude::{Expiration, KeysInterface};
use kxed_plugin_redis::RedisPool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 值前加一字节标记：`GETRANGE` 对不存在的 key 回空串，标记让空值与未命中可区分。
const MARKER: u8 = 1;
const WARN_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub(crate) struct RedisCache {
    inner: Arc<Inner>,
}

struct Inner {
    pool: RedisPool,
    prefix: String,
    expire: Expire,
    max_value_bytes: usize,
    refresh: Duration,
    generation: Mutex<Option<(i64, Instant)>>,
    last_warn: Mutex<Option<Instant>>,
}

/// 共享 Redis 上不允许无界写入，两种期限也只能选一种：Redis 没有「空闲续期但不超过绝对期限」的原语。
#[derive(Clone, Copy)]
pub(crate) enum Expire {
    Live(Duration),
    Idle(Duration),
}

impl Expire {
    fn millis(self) -> i64 {
        let (Self::Live(duration) | Self::Idle(duration)) = self;
        i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
    }
}

impl RedisCache {
    pub(crate) fn new(
        pool: RedisPool,
        prefix: &str,
        expire: Expire,
        max_value_bytes: u64,
        refresh: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                pool,
                prefix: format!("kxed:cache:{prefix}:"),
                expire,
                max_value_bytes: usize::try_from(max_value_bytes).unwrap_or(usize::MAX),
                refresh,
                generation: Mutex::new(None),
                last_warn: Mutex::new(None),
            }),
        }
    }

    pub(crate) async fn get(&self, key: &str) -> Result<Option<CacheValue>, CacheError> {
        let inner = &self.inner;
        let key = self.value_key(key).await?;
        // 多取一字节：超过本进程上限的值（别的进程按更大上限写入）当作未命中，不整条读进内存。
        let end = inner.max_value_bytes.saturating_add(1);
        let bytes: Option<Vec<u8>> = inner
            .pool
            .getrange(key.as_str(), 0, end)
            .await
            .map_err(|error| self.unavailable(error))?;
        let Some(bytes) =
            bytes.filter(|bytes| bytes.first() == Some(&MARKER) && bytes.len() <= end)
        else {
            return Ok(None);
        };
        if let Expire::Idle(_) = inner.expire {
            let _: i64 = inner
                .pool
                .pexpire(key.as_str(), inner.expire.millis(), None)
                .await
                .map_err(|error| self.unavailable(error))?;
        }
        Ok(Some(CacheValue::from(&bytes[1..])))
    }

    pub(crate) async fn insert(&self, key: &str, value: &[u8]) -> Result<(), CacheError> {
        let inner = &self.inner;
        let key = self.value_key(key).await?;
        if value.len() > inner.max_value_bytes {
            let _: i64 = inner
                .pool
                .del(key.as_str())
                .await
                .map_err(|error| self.unavailable(error))?;
            return Err(CacheError::ValueTooLarge);
        }
        let mut stored = Vec::with_capacity(value.len() + 1);
        stored.push(MARKER);
        stored.extend_from_slice(value);
        let expire = Some(Expiration::PX(inner.expire.millis()));
        inner
            .pool
            .set::<(), _, _>(key.as_str(), stored.as_slice(), expire, None, false)
            .await
            .map_err(|error| self.unavailable(error))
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

    pub(crate) async fn invalidate_all(&self) -> Result<(), CacheError> {
        let next: i64 = self
            .inner
            .pool
            .incr(self.generation_key())
            .await
            .map_err(|error| self.unavailable(error))?;
        *lock(&self.inner.generation) = Some((next, Instant::now()));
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
        if let Some((value, fetched)) = *lock(&self.inner.generation) {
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
        *lock(&self.inner.generation) = Some((value, Instant::now()));
        Ok(value)
    }

    fn unavailable(&self, error: impl std::fmt::Display) -> CacheError {
        let mut last = lock(&self.inner.last_warn);
        if last.is_none_or(|at| at.elapsed() >= WARN_INTERVAL) {
            *last = Some(Instant::now());
            tracing::warn!(%error, "cache: redis command failed");
        }
        CacheError::Unavailable
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
