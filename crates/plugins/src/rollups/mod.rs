//! 基于 SeaORM 强类型的增量预聚合引擎：派生宏编译期绑定实体与列、四库一致快照、逐格 Diff 写入、单水位线发布、`WriteGuard` 护栏、`ReportCutoff`、`FactFeed`、CLI 与指标。

mod clock;
mod commands;
mod config;
mod ctx;
mod cutoff;
mod engine;
mod error;
mod facts;
mod guard;
mod handle;
mod metrics;
mod model;
mod plugin;
mod scheduler;
mod snapshot;
mod store;
#[cfg(test)]
mod tests;

/// 供 `#[derive(RollupKey)]`、`#[derive(RollupSlice)]` 与 `#[derive(RollupMeasures)]` 展开引用的隐藏路径。
#[doc(hidden)]
pub mod __private {
    pub use crate::rollups::model::estimated_value_bytes;
    pub use sea_orm;
}

pub use clock::{
    add_duration, datetime_to_micros, elapsed_secs, floor_tick, format_sql_timestamp,
    micros_to_datetime, next_tick_after, sub_duration, RollupClock, RollupDayValue,
    SharedRollupClock, SystemRollupClock, UtcDay,
};
pub use config::{
    validate_table_prefix, RollupsConfig, RollupsGuardMode, DEFAULT_MAX_RECOMPUTE_BYTES,
    DEFAULT_MAX_ROWS_PER_TX, DEFAULT_TABLE_PREFIX, MAX_TABLE_PREFIX_BYTES,
};
pub use ctx::AppCtxRollups;
pub use cutoff::ReportCutoff;
pub use engine::{
    build_insert_statement, compute_cell_diff, load_existing_rows, refresh_rollup,
    refresh_rollup_day, refresh_rollup_slices, upsert_typed_rows_within, CheckReport, RollupEngine,
    RollupStatusEntry, RollupWorkKind, RollupsStatusSnapshot, TickReport, WorkReport,
};
pub use error::{RollupError, UnmarkedSourceWriteError};
pub use facts::{
    cutoff_not_published_response, into_fact_http_response, require_published_cutoff,
    FactCountEntry, FactFeed, FactPage, FactPageOptions, FactRecord, FactSourceSpec, SinceCursor,
    SourceFacts, DEFAULT_FACT_PAGE_LIMIT, FACT_RETRY_AFTER_SECS, MAX_FACT_PAGE_LIMIT,
};
pub use guard::{
    is_untracked, is_within_migration, untracked, within_marked_tx, within_migration,
    GuardedConnection, GuardedTransaction, WriteGuard,
};
pub use handle::Rollups;
pub use kxed_macros::{RollupKey, RollupMeasures, RollupSlice};
pub use metrics::{
    METRIC_DRIFT_TOTAL, METRIC_LAG_SECONDS, METRIC_ROUND_DURATION_SECONDS,
    METRIC_WRITTEN_ROWS_TOTAL,
};
pub use model::{
    RollupKey, RollupMeasures, RollupRow, RollupSlice, RollupSource, RollupSourceSpec, RollupSpec,
    WatchedTableRule, DEFAULT_SLICES_PER_CALL, DEFAULT_SLICE_CHUNK_SIZE,
};
pub use plugin::{RollupsCapability, RollupsPlugin};
pub use snapshot::{
    mysql_physical_clock_sql, postgres_physical_clock_sql, tidb_as_of_sql, tidb_physical_clock_sql,
    tidb_session_snapshot_sql, transaction_options_for, NoopSnapshotUsageCollector,
    SnapshotBackend, SnapshotCtx, SnapshotSession, SnapshotUsage, SnapshotUsageCollector,
};
pub use store::{
    DoneDays, MarkRow, RollupLedgerStore, RollupStore, RollupTables, RollupWriteLock, WindowRow,
    WriteLockGuard, APP_WINDOW_KEY, MARKS_TABLE_SUFFIX, WINDOWS_TABLE_SUFFIX,
};
