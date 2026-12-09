//! `Rollups` 主运行时句柄：注入 `AppState`，提供同事务打标、报表水位线查询、刻度推进、按天工作与写入护栏访问。

use crate::rollups::clock::UtcDay;
use crate::rollups::config::RollupsConfig;
use crate::rollups::cutoff::{LocalReportCache, ReportCutoff};
use crate::rollups::engine::{
    CheckReport, RollupEngine, RollupsStatusSnapshot, TickReport, WorkReport,
};
use crate::rollups::error::RollupError;
use crate::rollups::guard::{is_within_migration, record_tx_mark, WriteGuard};
use crate::rollups::model::RollupSpec;
use crate::rollups::store::{RollupLedgerStore, WindowRow};
use sea_orm::prelude::DateTimeUtc;
use sea_orm::DatabaseTransaction;

/// 注册于 `AppState` 的预聚合运行时主句柄。
#[derive(Clone)]
pub struct Rollups {
    engine: RollupEngine,
    #[cfg(feature = "cache")]
    cache: Option<crate::cache::Cache>,
    fallback_cache: LocalReportCache,
}

impl Rollups {
    pub fn new(engine: RollupEngine) -> Self {
        Self {
            engine,
            #[cfg(feature = "cache")]
            cache: None,
            fallback_cache: LocalReportCache::default(),
        }
    }

    #[cfg(feature = "cache")]
    #[must_use]
    pub fn with_cache(mut self, cache: crate::cache::Cache) -> Self {
        self.cache = Some(cache);
        self
    }

    pub fn engine(&self) -> &RollupEngine {
        &self.engine
    }

    pub fn store(&self) -> &dyn RollupLedgerStore {
        self.engine.store()
    }

    pub fn config(&self) -> &RollupsConfig {
        self.engine.config()
    }

    pub fn write_guard(&self) -> &WriteGuard {
        self.engine.write_guard()
    }

    /// 在业务事务内为强类型汇总表 `R` 写入待重算切片标记；处于迁移作用域内时自动跳过。
    pub async fn mark_within<R: RollupSpec>(
        &self,
        txn: &DatabaseTransaction,
        slice: &R::Slice,
    ) -> Result<(), RollupError> {
        if is_within_migration() {
            return Ok(());
        }
        let encoded = serde_json::to_string(slice).map_err(|error| {
            RollupError::invalid(format!("failed to encode rollup slice: {error}"))
        })?;
        let now = self.engine.snapshot().clock().now();
        self.engine
            .store()
            .mark_within_tx(txn, R::NAME, &encoded, now)
            .await?;
        record_tx_mark(R::NAME);
        Ok(())
    }

    /// 单次查账本获取当前请求/任务的 `ReportCutoff` 水位线句柄。
    pub async fn report_cutoff(&self) -> Result<ReportCutoff, RollupError> {
        let dialect = self
            .engine
            .snapshot()
            .detect_dialect(self.store().db())
            .await?;
        let now = self
            .engine
            .snapshot()
            .physical_now(self.store().db(), dialect)
            .await?;
        let windows = self.store().all_window_rows().await?;
        Ok(ReportCutoff::new(
            now,
            self.config().tick_interval,
            windows,
            #[cfg(feature = "cache")]
            self.cache.clone(),
            self.fallback_cache.clone(),
        ))
    }

    /// 迁移执行完毕后写入全局 `schema_changed_at`，让后续刻度与按天工作跳过旧表结构快照。
    pub async fn record_schema_changed(&self) -> Result<DateTimeUtc, RollupError> {
        let dialect = self
            .engine
            .snapshot()
            .detect_dialect(self.store().db())
            .await?;
        let now = self
            .engine
            .snapshot()
            .physical_now(self.store().db(), dialect)
            .await?;
        self.store().record_schema_changed_at(now).await?;
        Ok(now)
    }

    /// 运行一次实时刻度发布。
    pub async fn run_tick(&self) -> Result<TickReport, RollupError> {
        self.engine.run_tick().await
    }

    /// 以显式目标刻度运行一次增量发布。
    pub async fn run_tick_at(&self, target_cutoff: DateTimeUtc) -> Result<TickReport, RollupError> {
        self.engine.run_tick_at(target_cutoff).await
    }

    /// 运行一次按天重算、回填与每晚重扫工作。
    pub async fn run_work(&self, max_days: Option<usize>) -> Result<WorkReport, RollupError> {
        self.engine.run_work(max_days).await
    }

    /// 排期某张汇总表的按天重算区间。
    pub async fn schedule_rebuild(
        &self,
        name: &str,
        from: UtcDay,
        to: UtcDay,
    ) -> Result<WindowRow, RollupError> {
        self.engine.schedule_rebuild(name, from, to).await
    }

    /// 只读核对指定汇总表区间的数据一致性。
    pub async fn check_range(
        &self,
        name: &str,
        from: UtcDay,
        to: UtcDay,
    ) -> Result<CheckReport, RollupError> {
        self.engine.check_range(name, from, to).await
    }

    /// 只读核对指定切片 JSON 的数据一致性。
    pub async fn check_slice_json(
        &self,
        name: &str,
        slice_json: &str,
    ) -> Result<CheckReport, RollupError> {
        self.engine.check_slice_json(name, slice_json).await
    }

    /// 重置指定汇总表的单日连崩熔断计数。
    pub async fn reset_crash(&self, name: &str, day: Option<UtcDay>) -> Result<bool, RollupError> {
        self.engine.reset_crash(name, day).await
    }

    /// 查询全局与全部汇总表的当前账本状态。
    pub async fn status(&self) -> Result<RollupsStatusSnapshot, RollupError> {
        self.engine.status().await
    }
}
