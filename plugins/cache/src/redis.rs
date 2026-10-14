//! Redis 存储格式见 README「Redis 后端」：值 key 带 generation，`invalidate_all` 只 `INCR` generation，
//! 旧代 key 靠过期自然消失，不 SCAN、不用 hash tag。

use crate::{CacheError, CacheValue};
use kxed_plugin_redis::fred::prelude::{
    Error, ErrorKind, Expiration, KeysInterface, LuaInterface, SetOptions, TransactionInterface,
    Value,
};
use kxed_plugin_redis::RedisPool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 值前的 9 字节头：一字节标记让空值与未命中可区分（`GETRANGE` 对不存在的 key 回空串），
/// 其后是 `time_to_live` 的绝对期限（Unix 毫秒，大端），空闲续期不越过它。
const MARKER: u8 = 1;
const HEADER: usize = 9;
const WARN_INTERVAL: Duration = Duration::from_secs(10);
/// 跳过值前的头再比较；不看头里的期限，已到期的值删掉也不改变结论。
const REMOVE_IF_EQUAL: &str = "local stored = redis.call('GET', KEYS[1]) if stored and string.byte(stored, 1) == 1 and string.sub(stored, 10) == ARGV[1] then return redis.call('DEL', KEYS[1]) end return 0";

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

/// 共享 Redis 上不允许无界写入，两项至少有一项；构造方保证。
#[derive(Clone, Copy)]
pub(crate) struct Expire {
    pub(crate) live: Option<Duration>,
    pub(crate) idle: Option<Duration>,
}

impl Expire {
    /// 写入时的 PX：两项都有时取较短者。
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

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, millis)
}

fn px(milliseconds: u64) -> i64 {
    i64::try_from(milliseconds.max(1)).unwrap_or(i64::MAX)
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
        let limit = inner.max_value_bytes.saturating_add(HEADER);
        let bytes: Option<Vec<u8>> = inner
            .pool
            .getrange(key.as_str(), 0, limit)
            .await
            .map_err(|error| self.unavailable(error))?;
        let Some(bytes) = bytes
            .filter(|bytes| bytes.len() >= HEADER && bytes.len() <= limit && bytes[0] == MARKER)
        else {
            return Ok(None);
        };
        let mut deadline = [0_u8; 8];
        deadline.copy_from_slice(&bytes[1..HEADER]);
        let remaining = u64::from_be_bytes(deadline).saturating_sub(now_millis());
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
        Ok(Some(CacheValue::from(&bytes[HEADER..])))
    }

    /// `ttl` 替代 `time_to_live` 作为本条的绝对期限，`time_to_idle` 照常生效。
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

    /// `SET NX` 未写入时服务端回 nil，其余情况回 `OK`。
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
        let mut stored = Vec::with_capacity(value.len() + HEADER);
        stored.push(MARKER);
        stored.extend_from_slice(&expire.deadline(now_millis()).to_be_bytes());
        stored.extend_from_slice(value);
        let expiration = Some(Expiration::PX(px(expire.initial())));
        let reply: Option<String> = self
            .inner
            .pool
            .set(key, stored.as_slice(), expiration, options, false)
            .await?;
        Ok(reply.is_some())
    }

    /// `SET NX PX` 与 `INCRBY` 在同一个 `MULTI` 里执行：期限只在计数创建时设一次，
    /// 两条命令之间 key 不会过期，也就不会留下没有期限的计数。
    pub(crate) async fn increment(
        &self,
        key: &str,
        delta: i64,
        ttl: Duration,
    ) -> Result<i64, CacheError> {
        let key = self.value_key(key).await?;
        let transaction = self.inner.pool.multi();
        let expiration = Some(Expiration::PX(px(millis(ttl))));
        let executed = async {
            transaction
                .set::<(), _, _>(key.as_str(), 0_i64, expiration, Some(SetOptions::NX), false)
                .await?;
            transaction.incr_by::<(), _>(key.as_str(), delta).await?;
            transaction.exec::<(Value, i64)>(true).await
        };
        match executed.await {
            Ok((_, count)) => Ok(count),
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
        let removed: i64 = self
            .inner
            .pool
            .eval(REMOVE_IF_EQUAL, vec![key], vec![expected.to_owned()])
            .await
            .map_err(|error| self.unavailable(error))?;
        Ok(removed == 1)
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
        self.warn(error);
        CacheError::Unavailable
    }

    /// 非幂等写的失败：确定没交给连接时才是 `Unavailable`，其余（超时、断连、协议错误）结局未知。
    fn unsettled(&self, error: Error) -> CacheError {
        let outcome = if never_sent(&error) {
            CacheError::Unavailable
        } else {
            CacheError::Indeterminate
        };
        self.warn(error);
        outcome
    }

    fn warn(&self, error: impl std::fmt::Display) {
        let mut last = lock(&self.inner.last_warn);
        if last.is_none_or(|at| at.elapsed() >= WARN_INTERVAL) {
            *last = Some(Instant::now());
            tracing::warn!(%error, "cache: redis command failed");
        }
    }
}

/// fred 在交给连接之前就拒绝的三种情况：命令队列满、fail-fast 发现未连接、router 已关闭。
/// `Canceled` 也会发给在途命令，只能按 fail-fast 的原文认定；原文变化时落到 `Indeterminate`，不会误判为可重发。
fn never_sent(error: &Error) -> bool {
    match error.kind() {
        ErrorKind::Backpressure => true,
        ErrorKind::Canceled => error.details() == "Connection closed unexpectedly.",
        ErrorKind::Unknown => matches!(
            error.details(),
            "Client is not initialized." | "Failed to send command to router."
        ),
        _ => false,
    }
}

/// 带 9 字节头的缓存值不是整数串，`INCRBY` 回 `not an integer`；超出 i64 回 `would overflow`。
fn not_a_counter(details: &str) -> bool {
    details.contains("not an integer") || details.contains("overflow")
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_errors_raised_before_sending_count_as_not_executed() {
        let unsent = [
            Error::new(ErrorKind::Backpressure, "Max in-flight commands reached."),
            Error::new(ErrorKind::Canceled, "Connection closed unexpectedly."),
            Error::new(ErrorKind::Unknown, "Failed to send command to router."),
        ];
        assert!(unsent.iter().all(never_sent));
        let maybe_applied = [
            Error::new(ErrorKind::Timeout, "Request timed out."),
            Error::new(ErrorKind::IO, "Connection reset by peer."),
            Error::new(ErrorKind::Canceled, "Canceled."),
            Error::new(ErrorKind::Canceled, "Connection(s) closed."),
            Error::new(ErrorKind::Protocol, "Unexpected frame."),
        ];
        assert!(!maybe_applied.iter().any(never_sent));
    }
}
