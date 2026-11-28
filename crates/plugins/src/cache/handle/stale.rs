//! 过期后先返回旧值并后台刷新：值前带 8 字节「新鲜期限」（Unix 毫秒，大端），后端期限取 `stale`。

use super::compute::tolerate;
use crate::cache::{Cache, CacheError, CacheKey, CacheValue};
use kxed_core::catch_handler_panic;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fmt::Display;
use std::future::Future;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 刷新锁只在刷新进程崩溃、来不及释放时兜底；刷新结束（成功或失败）立即释放。
const REFRESH_LOCK_TTL: Duration = Duration::from_secs(60);
const FRESH_HEADER: usize = 8;

impl Cache {
    /// `fresh` 窗口内直接返回；超过 `fresh` 且未过 `stale` 时先返回现存值并派生受管后台任务单飞刷新；超过 `stale` 时同步重算。
    ///
    /// ```
    /// use kxed_core::AppErr;
    /// use kxed_plugins::cache::Cache;
    /// use serde::{Deserialize, Serialize};
    /// use std::time::Duration;
    ///
    /// #[derive(Serialize, Deserialize)]
    /// struct Rates {
    ///     usd: f64,
    /// }
    ///
    /// async fn load_rates() -> Result<Rates, AppErr> {
    ///     Ok(Rates { usd: 7.2 })
    /// }
    ///
    /// async fn rates(cache: &Cache) -> Result<Rates, AppErr> {
    ///     cache
    ///         .get_or_compute_stale("rates", Duration::from_secs(60), Duration::from_secs(600), load_rates)
    ///         .await
    /// }
    /// ```
    pub async fn get_or_compute_stale<V, E, F, Fut>(
        &self,
        key: impl Into<CacheKey>,
        fresh: Duration,
        stale: Duration,
        compute: F,
    ) -> Result<V, E>
    where
        V: Serialize + DeserializeOwned + Send + 'static,
        E: From<CacheError> + Display + Send + 'static,
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<V, E>> + Send + 'static,
    {
        let key = key.into();
        let read_at = now_ms();
        let hit = match self.get(&key).await {
            Ok(Some(bytes)) => decode::<V>(&bytes),
            Ok(None) => None,
            Err(error) => {
                tolerate::<E>(error)?;
                None
            }
        };
        if let Some((fresh_until, value)) = hit {
            if read_at >= fresh_until {
                self.refresh_in_background(key, fresh, stale, compute).await;
            }
            return Ok(value);
        }
        let value = compute().await?;
        match self.store_stale(&key, &value, fresh, stale).await {
            Ok(()) => Ok(value),
            Err(error) => tolerate(error).map(|()| value),
        }
    }

    async fn store_stale<V: Serialize>(
        &self,
        key: &str,
        value: &V,
        fresh: Duration,
        stale: Duration,
    ) -> Result<(), CacheError> {
        match encode(value, fresh, stale) {
            Some(stored) => self.insert_with_ttl(key, stored, stale).await,
            None => Ok(()),
        }
    }

    /// 未抢到刷新锁、无受管任务组或任务组已关闭时跳过后台刷新，调用方直接读取现存值。
    async fn refresh_in_background<V, E, F, Fut>(
        &self,
        key: CacheKey,
        fresh: Duration,
        stale: Duration,
        compute: F,
    ) where
        V: Serialize + Send + 'static,
        E: From<CacheError> + Display + Send + 'static,
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<V, E>> + Send + 'static,
    {
        let Some(tasks) = self.tasks() else {
            return;
        };
        let Ok(Some(lock)) = self
            .try_lock(format!("stale:{key}"), REFRESH_LOCK_TTL)
            .await
        else {
            return;
        };
        let cache = self.clone();
        let refresh = async move {
            match catch_handler_panic("cache", async { compute().await }).await {
                Err(panic) => {
                    tracing::warn!(location = ?panic.location, "cache: stale refresh panicked, serving the old value");
                }
                Ok(Ok(value)) => {
                    if let Some(stored) = encode(&value, fresh, stale) {
                        if let Err(error) = cache.insert_with_ttl(&*key, stored, stale).await {
                            tracing::warn!(%error, "cache: stale refresh could not write the value");
                        }
                    }
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "cache: stale refresh failed, serving the old value")
                }
            }
            if let Err(error) = lock.release().await {
                tracing::warn!(%error, "cache: stale refresh lock was not released");
            }
            Ok(())
        };
        if let Err(error) = tasks.spawn("cache-stale-refresh", refresh) {
            tracing::warn!(%error, "cache: stale refresh was not scheduled");
        }
    }
}

fn encode<V: Serialize>(value: &V, fresh: Duration, stale: Duration) -> Option<Vec<u8>> {
    let body = serde_json::to_vec(value)
        .inspect_err(|error| {
            tracing::warn!(%error, "cache: value is not JSON-encodable, returned uncached");
        })
        .ok()?;
    let fresh_until = now_ms().saturating_add(millis(fresh.min(stale)));
    let mut stored = Vec::with_capacity(FRESH_HEADER + body.len());
    stored.extend_from_slice(&fresh_until.to_be_bytes());
    stored.extend_from_slice(&body);
    Some(stored)
}

fn decode<V: DeserializeOwned>(bytes: &CacheValue) -> Option<(u64, V)> {
    let (head, body) = bytes.split_at_checked(FRESH_HEADER)?;
    let fresh_until = u64::from_be_bytes(head.try_into().ok()?);
    Some((fresh_until, serde_json::from_slice(body).ok()?))
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, millis)
}
