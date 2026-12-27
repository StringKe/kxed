//! 预聚合核心引擎：注册强类型 `RollupSpec` 并协调实时刻度发布、按天重算/回填、每晚重扫纠偏、只读核对与测试同步刷新。

mod adapter;
mod check;
mod diff;
mod recompute;
mod refresh;
mod round;
mod work;
mod work_cursor;

pub(crate) use adapter::{RegisteredRollup, wrap_registered};
pub use diff::{
    build_insert_statement, compute_cell_diff, load_existing_rows, upsert_typed_rows_within,
};
pub use refresh::{refresh_rollup, refresh_rollup_day, refresh_rollup_slices};

use crate::rollups::clock::{UtcDay, add_duration, elapsed_secs};
use crate::rollups::config::RollupsConfig;
use crate::rollups::error::RollupError;
use crate::rollups::guard::WriteGuard;
use crate::rollups::model::RollupSpec;
use crate::rollups::snapshot::{SnapshotBackend, SnapshotUsage};
use crate::rollups::store::{APP_WINDOW_KEY, RollupLedgerStore, RollupStore, WindowRow};
use sea_orm::prelude::DateTimeUtc;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// 实时刻度运行结果。
#[derive(Clone, Debug, PartialEq)]
pub struct TickReport {
    /// 本轮发布的全局水位线；因旧代码版本或尚未到刻度未发布时为 `None`。
    pub published_at: Option<DateTimeUtc>,
    /// 本轮是否因 GC 保留窗或 `schema_changed_at` 跳过了中间刻度。
    pub skipped_ticks: bool,
    /// 本轮因账本版本高于代码版本放弃发布。
    pub stale_code_version: bool,
    /// 各汇总表本轮写入的净变更行数。
    pub written_rows_by_rollup: BTreeMap<String, u64>,
    /// 本轮总写入行数。
    pub total_written_rows: u64,
    /// 本轮参与重算的切片总数。
    pub recomputed_slices: usize,
    /// 触发防 OOM 二分拆批的次数。
    pub split_batches: usize,
    /// 因单片仍超内存上限而被跳过的片数。
    pub skipped_oversize_slices: usize,
    /// 本轮跨越多事务分批提交的事务总数。
    pub write_transactions: usize,
    /// 可选快照资源用量（如 TiDB RU）。
    pub usage: SnapshotUsage,
}

/// 按天重算、回填与每晚重扫的工作类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RollupWorkKind {
    Rebuild,
    Rescan,
}

/// 单次 `run_work` 执行报告。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkReport {
    pub processed_days: usize,
    pub written_rows: u64,
    pub drifted_cells: u64,
    pub pruned_marks: u64,
    pub paused_days: usize,
    pub skipped_stale_schema: bool,
    pub waiting_rebuild_after: usize,
    pub split_batches: usize,
    pub skipped_oversize_slices: usize,
}

/// 只读核对报告（`rollups check`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CheckReport {
    pub rollup: String,
    pub checked_days: usize,
    pub checked_cells: usize,
    pub mismatched_cells: usize,
    pub missing_cells: usize,
    pub extra_cells: usize,
    pub skipped_oversize_slices: usize,
}

impl CheckReport {
    pub fn is_clean(&self) -> bool {
        self.mismatched_cells == 0
            && self.missing_cells == 0
            && self.extra_cells == 0
            && self.skipped_oversize_slices == 0
    }

    pub fn diff_total(&self) -> usize {
        self.mismatched_cells + self.missing_cells + self.extra_cells
    }
}

/// 单张汇总表的状态摘要（供 `rollups status` 展示）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RollupStatusEntry {
    pub rollup: String,
    pub code_version: i32,
    pub ledger_version: Option<i32>,
    pub published_at: Option<DateTimeUtc>,
    pub rebuild_from: Option<UtcDay>,
    pub rebuild_next: Option<UtcDay>,
    pub rescan_from: Option<UtcDay>,
    pub rescan_next: Option<UtcDay>,
    pub crash_count: u32,
    pub paused_until: Option<DateTimeUtc>,
}

/// 全局与分表状态快照。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RollupsStatusSnapshot {
    pub published_at: Option<DateTimeUtc>,
    pub schema_changed_at: Option<DateTimeUtc>,
    pub lag_secs: Option<u64>,
    pub tables: Vec<RollupStatusEntry>,
}

/// 增量预聚合核心运行时引擎。
#[derive(Clone)]
pub struct RollupEngine {
    pub(crate) store: Arc<dyn RollupLedgerStore>,
    pub(crate) config: RollupsConfig,
    pub(crate) snapshot: SnapshotBackend,
    pub(crate) rollups: Vec<Arc<dyn RegisteredRollup>>,
    pub(crate) guard: WriteGuard,
}

impl RollupEngine {
    pub fn new(store: RollupStore, config: RollupsConfig, snapshot: SnapshotBackend) -> Self {
        Self::with_ledger_store(Arc::new(store), config, snapshot)
    }

    pub fn with_ledger_store(
        store: Arc<dyn RollupLedgerStore>,
        config: RollupsConfig,
        snapshot: SnapshotBackend,
    ) -> Self {
        let guard = WriteGuard::new(config.write_guard_mode);
        Self {
            store,
            config,
            snapshot,
            rollups: Vec::new(),
            guard,
        }
    }

    /// 注册一张强类型汇总表并自动将其来源表规则同步到 `WriteGuard`。
    pub fn register<R: RollupSpec>(&mut self, spec: R) -> Result<(), RollupError> {
        if self
            .rollups
            .iter()
            .any(|existing| existing.name() == R::NAME)
        {
            return Err(RollupError::invalid(format!(
                "rollup `{}` is already registered",
                R::NAME
            )));
        }
        let adapter = wrap_registered(spec);
        for rule in adapter.watch_rules() {
            self.guard.register_rule(rule);
        }
        self.rollups.push(adapter);
        Ok(())
    }

    pub fn store(&self) -> &dyn RollupLedgerStore {
        self.store.as_ref()
    }

    pub fn config(&self) -> &RollupsConfig {
        &self.config
    }

    pub fn snapshot(&self) -> &SnapshotBackend {
        &self.snapshot
    }

    pub fn write_guard(&self) -> &WriteGuard {
        &self.guard
    }

    pub fn is_empty(&self) -> bool {
        self.rollups.is_empty()
    }

    pub fn rollup_names(&self) -> Vec<&'static str> {
        self.rollups.iter().map(|r| r.name()).collect()
    }

    pub(crate) fn find_rollup(&self, name: &str) -> Result<Arc<dyn RegisteredRollup>, RollupError> {
        self.rollups
            .iter()
            .find(|r| r.name() == name)
            .cloned()
            .ok_or_else(|| RollupError::NotFound(name.to_owned()))
    }

    /// 查询全局与全部已注册汇总表的账本状态快照。
    pub async fn status(&self) -> Result<RollupsStatusSnapshot, RollupError> {
        let dialect = self.snapshot.detect_dialect(self.store.db()).await?;
        let now = self.snapshot.physical_now(self.store.db(), dialect).await?;
        let rows = self.store.all_window_rows().await?;
        let app = rows.get(APP_WINDOW_KEY);
        let published_at = app.and_then(|row| row.published_at);
        let schema_changed_at = app.and_then(|row| row.schema_changed_at);
        let lag_secs = published_at.map(|c| {
            let delta = elapsed_secs(now, c).max(0);
            u64::try_from(delta).unwrap_or(0)
        });
        let tables = self
            .rollups
            .iter()
            .map(|r| {
                let row = rows.get(r.name());
                RollupStatusEntry {
                    rollup: r.name().to_owned(),
                    code_version: r.version(),
                    ledger_version: row.map(|entry| entry.version),
                    published_at: row.and_then(|entry| entry.published_at),
                    rebuild_from: row.and_then(|entry| entry.rebuild_from),
                    rebuild_next: row.and_then(|entry| entry.rebuild_next),
                    rescan_from: row.and_then(|entry| entry.rescan_from),
                    rescan_next: row.and_then(|entry| entry.rescan_next),
                    crash_count: row.map_or(0, |entry| entry.crash_count),
                    paused_until: row.and_then(|entry| entry.paused_until),
                }
            })
            .collect();
        Ok(RollupsStatusSnapshot {
            published_at,
            schema_changed_at,
            lag_secs,
            tables,
        })
    }

    /// 排期某张表的按天重算区间，并自动清除区间内的 `DoneDays` 标记与设置 `rebuild_after`。
    pub async fn schedule_rebuild(
        &self,
        name: &str,
        from: UtcDay,
        to: UtcDay,
    ) -> Result<WindowRow, RollupError> {
        let rollup = self.find_rollup(name)?;
        let dialect = self.snapshot.detect_dialect(self.store.db()).await?;
        let now = self.snapshot.physical_now(self.store.db(), dialect).await?;
        let rebuild_after = add_duration(now, self.config.rebuild_delay);
        let row = self
            .store
            .schedule_rebuild(name, rollup.version(), from, to, rebuild_after, now)
            .await?;
        self.store.done_days().clear_range(name, from, to).await;
        if let Some(rebuild_from) = row.rebuild_from {
            let scope = crate::rollups::store::DoneDayScope::for_rebuild(
                row.version,
                rebuild_from,
                row.rebuild_after,
            );
            self.store
                .done_days()
                .clear_range_scoped(name, &scope, from, to)
                .await;
        }
        Ok(row)
    }

    /// 清除指定汇总表（或特定日）的崩溃计数与熔断暂停状态。
    pub async fn reset_crash(&self, name: &str, day: Option<UtcDay>) -> Result<bool, RollupError> {
        let _ = self.find_rollup(name)?;
        let dialect = self.snapshot.detect_dialect(self.store.db()).await?;
        let now = self.snapshot.physical_now(self.store.db(), dialect).await?;
        self.store.reset_crash(name, day, now).await
    }

    pub(crate) fn write_lock_wait(&self) -> Duration {
        Duration::from_secs(60)
    }
}
