//! 报表水位线句柄 `ReportCutoff`：单次请求/任务内仅查一次账本并缓存，提供截止时刻截断、滞后判断、重算进度与按 `(report, params, C)` 缓存报表结果。

use crate::rollups::clock::{datetime_to_micros, elapsed_secs, UtcDay};
use crate::rollups::error::RollupError;
use crate::rollups::model::RollupSpec;
use crate::rollups::store::{WindowRow, APP_WINDOW_KEY};
use kxed_utils::algo::LruCache;
use parking_lot::Mutex;
use sea_orm::prelude::DateTimeUtc;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FALLBACK_CACHE_CAPACITY: usize = 512;
type CachedReportEntry = (Instant, Vec<u8>);

/// 进程内有界报表缓存（仅在未启用或未注册 `CachePlugin` 时作为降级兜底）。
#[derive(Clone)]
pub(crate) struct LocalReportCache {
    inner: Arc<Mutex<LruCache<String, CachedReportEntry>>>,
}

impl Default for LocalReportCache {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(LruCache::new(FALLBACK_CACHE_CAPACITY))),
        }
    }
}

impl LocalReportCache {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        let mut guard = self.inner.lock();
        let entry = guard.get(&key.to_owned())?.clone();
        if entry.0 <= Instant::now() {
            guard.remove(&key.to_owned());
            return None;
        }
        Some(entry.1)
    }

    fn insert(&self, key: String, value: Vec<u8>, ttl: Duration) {
        if ttl.is_zero() {
            return;
        }
        let expiry = Instant::now() + ttl;
        self.inner.lock().insert(key, (expiry, value));
    }
}

/// 单次请求或任务内缓存的账本水位线视图。
#[derive(Clone)]
pub struct ReportCutoff {
    now: DateTimeUtc,
    tick_interval: Duration,
    windows: Arc<BTreeMap<String, WindowRow>>,
    #[cfg(feature = "cache")]
    cache: Option<crate::cache::Cache>,
    fallback_cache: LocalReportCache,
}

impl ReportCutoff {
    pub(crate) fn new(
        now: DateTimeUtc,
        tick_interval: Duration,
        windows: BTreeMap<String, WindowRow>,
        #[cfg(feature = "cache")] cache: Option<crate::cache::Cache>,
        fallback_cache: LocalReportCache,
    ) -> Self {
        Self {
            now,
            tick_interval,
            windows: Arc::new(windows),
            #[cfg(feature = "cache")]
            cache,
            fallback_cache,
        }
    }

    /// 全局已发布的水位线 `C`；首次刻度完成前为 `None`。
    pub fn published_at(&self) -> Option<DateTimeUtc> {
        self.windows
            .get(APP_WINDOW_KEY)
            .and_then(|row| row.published_at)
    }

    /// 将报表查询终点截断到不超过全局发布水位线 `C`；未发布时返回 `None`。
    pub fn clamp_end(&self, requested: DateTimeUtc) -> Option<DateTimeUtc> {
        let published = self.published_at()?;
        Some(requested.min(published))
    }

    /// 当前发布水位线相对物理时钟的滞后时长；尚未发布时返回 `None`。
    pub fn lag(&self) -> Option<Duration> {
        let published = self.published_at()?;
        let secs = elapsed_secs(self.now, published).max(0);
        Some(Duration::from_secs(u64::try_from(secs).unwrap_or(0)))
    }

    /// 判断当前是否处于同步延迟状态（未发布或滞后超过 3 个刻度周期）。
    pub fn is_lagging(&self) -> bool {
        let Some(lag) = self.lag() else {
            return true;
        };
        lag > self.tick_interval.saturating_mul(3)
    }

    /// 返回指定汇总表口径重算尚未到达的最近 UTC 日期；无进行中重算时返回 `None`。
    pub fn rebuilding<R: RollupSpec>(&self) -> Option<UtcDay> {
        self.rebuilding_by_name(R::NAME)
    }

    /// 按汇总表名查询口径重算尚未到达的最近 UTC 日期。
    pub fn rebuilding_by_name(&self, name: &str) -> Option<UtcDay> {
        let row = self.windows.get(name)?;
        row.has_pending_rebuild()
            .then_some(row.rebuild_next)
            .flatten()
    }

    /// 按 `(report, params, C)` 缓存报表结果；水位线未发布时直接计算且不落缓存。
    pub async fn remember<T, P, F, Fut>(
        &self,
        report: &str,
        params: &P,
        ttl: Duration,
        compute: F,
    ) -> Result<T, RollupError>
    where
        T: Serialize + DeserializeOwned,
        P: Serialize,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, RollupError>>,
    {
        let Some(cutoff) = self.published_at() else {
            return compute().await;
        };
        let key = build_cache_key(report, params, cutoff)?;
        if let Some(bytes) = self.read_cached(&key).await {
            if let Ok(value) = serde_json::from_slice::<T>(&bytes) {
                return Ok(value);
            }
        }
        let value = compute().await?;
        if let Ok(bytes) = serde_json::to_vec(&value) {
            self.write_cached(key, bytes, ttl).await;
        }
        Ok(value)
    }

    async fn read_cached(&self, key: &str) -> Option<Vec<u8>> {
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache {
            if let Ok(Some(bytes)) = cache.get(key).await {
                return Some(bytes.to_vec());
            }
            return None;
        }
        self.fallback_cache.get(key)
    }

    async fn write_cached(&self, key: String, bytes: Vec<u8>, ttl: Duration) {
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache {
            let _ = cache.insert_with_ttl(key, bytes, ttl).await;
            return;
        }
        self.fallback_cache.insert(key, bytes, ttl);
    }
}

fn build_cache_key<P: Serialize>(
    report: &str,
    params: &P,
    cutoff: DateTimeUtc,
) -> Result<String, RollupError> {
    let encoded = serde_json::to_vec(params).map_err(|error| {
        RollupError::invalid(format!("failed to serialize report params: {error}"))
    })?;
    let hash = blake3::hash(&encoded).to_hex();
    let cutoff_us = datetime_to_micros(cutoff);
    Ok(format!(
        "rollups:report:{report}:{cutoff_us}:{}",
        &hash[..32]
    ))
}
