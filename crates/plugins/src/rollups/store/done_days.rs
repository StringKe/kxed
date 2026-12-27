//! 并发按天重算完成标记（`DoneDays`），按口径版本与本轮工作范围隔离，防止旧重扫跳过新版重建。

use crate::rollups::clock::{UtcDay, datetime_to_micros};
use parking_lot::RwLock;
use sea_orm::prelude::DateTimeUtc;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
#[cfg(feature = "cache")]
use std::time::Duration;

#[cfg(feature = "cache")]
const DONE_DAY_TTL: Duration = Duration::from_secs(7 * 86_400);

type ScopedDoneMap = BTreeMap<(String, String), BTreeSet<UtcDay>>;

/// 按口径版本与本轮工作范围隔离的 `DoneDays` 作用域，避免上一版本或上一轮重扫标记误跳过新版重建。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct DoneDayScope(String);

impl DoneDayScope {
    pub(crate) fn for_rebuild(
        version: i32,
        from: UtcDay,
        rebuild_after: Option<DateTimeUtc>,
    ) -> Self {
        let after = rebuild_after
            .map(datetime_to_micros)
            .map_or_else(|| "none".to_owned(), |us| us.to_string());
        Self(format!("v{version}:rebuild:{from}:{after}"))
    }

    pub(crate) fn for_rescan(version: i32, from: UtcDay, rescanned_on: Option<UtcDay>) -> Self {
        let on = rescanned_on.map_or_else(|| "none".to_owned(), |d| d.to_string());
        Self(format!("v{version}:rescan:{from}:{on}"))
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

/// 并发按天重算协调器：记录在游标推进之前已经写事务提交的 `(rollup, day)`，供游标与实时刻度跳过。
#[derive(Clone)]
pub struct DoneDays {
    #[cfg(feature = "cache")]
    prefix: String,
    local: Arc<RwLock<BTreeMap<String, BTreeSet<UtcDay>>>>,
    scoped_local: Arc<RwLock<ScopedDoneMap>>,
    #[cfg(feature = "cache")]
    cache: Option<crate::cache::Cache>,
}

impl DoneDays {
    pub fn new(prefix: &str) -> Self {
        #[cfg(not(feature = "cache"))]
        let _ = prefix;
        Self {
            #[cfg(feature = "cache")]
            prefix: prefix.to_owned(),
            local: Arc::new(RwLock::new(BTreeMap::new())),
            scoped_local: Arc::new(RwLock::new(BTreeMap::new())),
            #[cfg(feature = "cache")]
            cache: None,
        }
    }

    #[cfg(feature = "cache")]
    #[must_use]
    pub fn with_cache(mut self, cache: crate::cache::Cache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// 在写事务提交后登记已完成的一天。
    pub async fn mark_done(&self, rollup: &str, day: UtcDay) {
        self.local
            .write()
            .entry(rollup.to_owned())
            .or_default()
            .insert(day);
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache {
            let key = self.cache_key(rollup, day);
            let _ = cache.insert_with_ttl(key, &b"1"[..], DONE_DAY_TTL).await;
        }
    }

    /// 在写事务提交后按口径版本与本轮工作范围登记已完成的一天。
    pub(crate) async fn mark_done_scoped(&self, rollup: &str, scope: &DoneDayScope, day: UtcDay) {
        self.scoped_local
            .write()
            .entry((rollup.to_owned(), scope.as_str().to_owned()))
            .or_default()
            .insert(day);
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache {
            let key = self.scoped_cache_key(rollup, scope, day);
            let _ = cache.insert_with_ttl(key, &b"1"[..], DONE_DAY_TTL).await;
        }
    }

    /// 检查某张表的某一天是否已由并发工作进程算完。
    pub async fn is_done(&self, rollup: &str, day: UtcDay) -> bool {
        if self
            .local
            .read()
            .get(rollup)
            .is_some_and(|days| days.contains(&day))
        {
            return true;
        }
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache {
            let key = self.cache_key(rollup, day);
            if matches!(cache.get(&key).await, Ok(Some(_))) {
                self.local
                    .write()
                    .entry(rollup.to_owned())
                    .or_default()
                    .insert(day);
                return true;
            }
        }
        false
    }

    /// 按口径版本与本轮工作范围检查某张表的某一天是否已由并发工作进程算完。
    pub(crate) async fn is_done_scoped(
        &self,
        rollup: &str,
        scope: &DoneDayScope,
        day: UtcDay,
    ) -> bool {
        let map_key = (rollup.to_owned(), scope.as_str().to_owned());
        if self
            .scoped_local
            .read()
            .get(&map_key)
            .is_some_and(|days| days.contains(&day))
        {
            return true;
        }
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache {
            let key = self.scoped_cache_key(rollup, scope, day);
            if matches!(cache.get(&key).await, Ok(Some(_))) {
                self.scoped_local
                    .write()
                    .entry(map_key)
                    .or_default()
                    .insert(day);
                return true;
            }
        }
        false
    }

    /// 清除指定表在某日或全部的完成标记（重新排期按天重算时调用）。
    pub async fn clear_day(&self, rollup: &str, day: UtcDay) {
        if let Some(days) = self.local.write().get_mut(rollup) {
            days.remove(&day);
        }
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache
            && let Err(err) = cache.invalidate(&self.cache_key(rollup, day)).await
        {
            tracing::warn!(
                target: "kxed::rollups",
                rollup,
                day = %day,
                error = %err,
                "failed to invalidate distributed rollup done-day cache entry"
            );
        }
    }

    /// 清除指定表在某作用域下的单日完成标记。
    pub(crate) async fn clear_day_scoped(&self, rollup: &str, scope: &DoneDayScope, day: UtcDay) {
        let map_key = (rollup.to_owned(), scope.as_str().to_owned());
        if let Some(days) = self.scoped_local.write().get_mut(&map_key) {
            days.remove(&day);
        }
        #[cfg(feature = "cache")]
        if let Some(cache) = &self.cache
            && let Err(err) = cache
                .invalidate(&self.scoped_cache_key(rollup, scope, day))
                .await
        {
            tracing::warn!(
                target: "kxed::rollups",
                rollup,
                scope = scope.as_str(),
                day = %day,
                error = %err,
                "failed to invalidate distributed rollup scoped done-day cache entry"
            );
        }
    }

    /// 清空某张表在 `[from, to]` 区间内的完成标记。
    pub async fn clear_range(&self, rollup: &str, from: UtcDay, to: UtcDay) {
        for day in UtcDay::iter_descending(from, to) {
            self.clear_day(rollup, day).await;
        }
    }

    /// 清空某张表在指定作用域下 `[from, to]` 区间内的完成标记。
    pub(crate) async fn clear_range_scoped(
        &self,
        rollup: &str,
        scope: &DoneDayScope,
        from: UtcDay,
        to: UtcDay,
    ) {
        for day in UtcDay::iter_descending(from, to) {
            self.clear_day_scoped(rollup, scope, day).await;
        }
    }

    #[cfg(feature = "cache")]
    fn cache_key(&self, rollup: &str, day: UtcDay) -> String {
        format!("rollups:{}done:{rollup}:{day}", self.prefix)
    }

    #[cfg(feature = "cache")]
    fn scoped_cache_key(&self, rollup: &str, scope: &DoneDayScope, day: UtcDay) -> String {
        format!(
            "rollups:{}done:{rollup}:{}:{day}",
            self.prefix,
            scope.as_str()
        )
    }
}
