//! 读穿缓存：字节与 JSON 两个入口共用同一套未命中、条件写、读回与后端故障降级流程。

use crate::cache::{Cache, CacheError, CacheKey, CacheValue};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::future::Future;
use std::time::Duration;

impl Cache {
    /// 读穿缓存：命中直接返回；未命中时计算并条件写入，竞争落败则读回先写入值，后端暂时故障时降级返回本次计算结果。
    pub async fn get_or_compute<V, E, F, Fut>(
        &self,
        key: impl Into<CacheKey>,
        ttl: Duration,
        compute: F,
    ) -> Result<CacheValue, E>
    where
        V: Into<CacheValue>,
        E: From<CacheError>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
    {
        self.read_through(
            key.into(),
            ttl,
            move || async move { compute().await.map(Into::into) },
            |value: &CacheValue| Some(value.clone()),
            |bytes: &CacheValue| Some(bytes.clone()),
        )
        .await
    }

    /// [`Self::get_or_compute`] 的 JSON 版本。读到解不开的值（结构改过）按未命中重算，但仅条件替换读到的那一份旧值：计算期间若已被并发写成新值则保留并返回新值，若已被删除则不回写；值编码失败时返回它但不写入。
    ///
    /// ```
    /// use kxed_core::AppErr;
    /// use kxed_plugins::cache::Cache;
    /// use serde::{Deserialize, Serialize};
    /// use std::time::Duration;
    ///
    /// #[derive(Serialize, Deserialize)]
    /// struct Plan {
    ///     name: String,
    ///     seats: u32,
    /// }
    ///
    /// async fn load_plan(account: &str) -> Result<Plan, AppErr> {
    ///     Ok(Plan { name: format!("{account}-team"), seats: 5 })
    /// }
    ///
    /// async fn plan(cache: &Cache, account: &str) -> Result<Plan, AppErr> {
    ///     let key = format!("plan:{account}");
    ///     cache.get_or_compute_json(key, Duration::from_secs(300), || load_plan(account)).await
    /// }
    /// ```
    pub async fn get_or_compute_json<V, E, F, Fut>(
        &self,
        key: impl Into<CacheKey>,
        ttl: Duration,
        compute: F,
    ) -> Result<V, E>
    where
        V: Serialize + DeserializeOwned,
        E: From<CacheError>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
    {
        self.read_through(
            key.into(),
            ttl,
            compute,
            encode_json,
            |bytes: &CacheValue| serde_json::from_slice(bytes).ok(),
        )
        .await
    }

    async fn read_through<V, E, F, Fut>(
        &self,
        key: CacheKey,
        ttl: Duration,
        compute: F,
        encode: impl FnOnce(&V) -> Option<CacheValue>,
        decode: impl Fn(&CacheValue) -> Option<V>,
    ) -> Result<V, E>
    where
        E: From<CacheError>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
    {
        let stale = match self.get(&key).await {
            Ok(Some(bytes)) => match decode(&bytes) {
                Some(value) => return Ok(value),
                None => Some(bytes),
            },
            Ok(None) => None,
            Err(error) => {
                tolerate::<E>(error)?;
                None
            }
        };
        let value = compute().await?;
        let Some(bytes) = encode(&value) else {
            return Ok(value);
        };
        let written = match stale.as_deref() {
            Some(expected) => {
                self.compare_and_swap(key.clone(), Some(expected), bytes, ttl)
                    .await
            }
            None => self.insert_if_absent(key.clone(), bytes, ttl).await,
        };
        match written {
            Ok(true) => Ok(value),
            Ok(false) => Ok(match self.get(&key).await {
                Ok(Some(bytes)) => decode(&bytes).unwrap_or(value),
                _ => value,
            }),
            Err(error) => tolerate(error).map(|()| value),
        }
    }
}

/// 缓存故障不变成读路径故障，后端已按限频写过 warn；key 或值超限是确定结论，照常返回。
pub(crate) fn tolerate<E: From<CacheError>>(error: CacheError) -> Result<(), E> {
    match error {
        CacheError::Unavailable | CacheError::Indeterminate => Ok(()),
        error => Err(error.into()),
    }
}

fn encode_json<V: Serialize>(value: &V) -> Option<CacheValue> {
    serde_json::to_vec(value)
        .inspect_err(|error| {
            tracing::warn!(%error, "cache: value is not JSON-encodable, returned uncached");
        })
        .ok()
        .map(CacheValue::from)
}
