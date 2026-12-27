//! 类型擦除的汇总表适配器：严格分离「快照只读重算」与「快照释放后的现值 Diff」，防止单连接池下双连接死锁。

use super::diff::{StagedRow, compute_cell_diff, load_existing_rows, stage_rows};
use super::recompute::recompute_slices_bounded;
use crate::rollups::clock::{UtcDay, sub_duration};
use crate::rollups::error::RollupError;
use crate::rollups::model::{RollupMeasures, RollupSlice, RollupSpec, WatchedTableRule};
use crate::rollups::snapshot::SnapshotCtx;
use crate::rollups::store::{DoneDayScope, RollupLedgerStore, WindowRow};
use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use sea_orm::prelude::DateTimeUtc;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

pub(crate) struct PreparedRollupWrites {
    pub(crate) rollup: String,
    pub(crate) rows: Vec<StagedRow>,
    pub(crate) recomputed_slices: usize,
    pub(crate) split_batches: usize,
    pub(crate) skipped_oversize_slices: usize,
}

pub(crate) struct DayCheckDiff {
    pub(crate) checked_cells: usize,
    pub(crate) mismatched_cells: usize,
    pub(crate) missing_cells: usize,
    pub(crate) extra_cells: usize,
    pub(crate) skipped_oversize_slices: usize,
}

/// 快照事务释放后持有的类型擦除重算结果，用于在写锁内与数据库现值做逐格 Diff。
#[async_trait]
pub(crate) trait RecomputedPayload: Send + Sync {
    async fn diff_for_write(
        self: Box<Self>,
        db: &DatabaseConnection,
    ) -> Result<PreparedRollupWrites, RollupError>;

    async fn diff_for_check(
        self: Box<Self>,
        db: &DatabaseConnection,
    ) -> Result<DayCheckDiff, RollupError>;
}

struct TypedRecomputed<R: RollupSpec> {
    rows: BTreeMap<R::Key, R::Measures>,
    succeeded_slices: Vec<R::Slice>,
    split_batches: usize,
    skipped_oversize_slices: usize,
}

#[async_trait]
impl<R: RollupSpec> RecomputedPayload for TypedRecomputed<R> {
    async fn diff_for_write(
        self: Box<Self>,
        db: &DatabaseConnection,
    ) -> Result<PreparedRollupWrites, RollupError> {
        if self.succeeded_slices.is_empty() {
            return Ok(PreparedRollupWrites {
                rollup: R::NAME.to_owned(),
                rows: Vec::new(),
                recomputed_slices: 0,
                split_batches: self.split_batches,
                skipped_oversize_slices: self.skipped_oversize_slices,
            });
        }
        let existing =
            load_existing_rows::<R::Key, R::Measures, R::Slice, _>(db, &self.succeeded_slices)
                .await?;
        let changes = compute_cell_diff(&existing, &self.rows);
        Ok(PreparedRollupWrites {
            rollup: R::NAME.to_owned(),
            rows: stage_rows(changes),
            recomputed_slices: self.succeeded_slices.len(),
            split_batches: self.split_batches,
            skipped_oversize_slices: self.skipped_oversize_slices,
        })
    }

    async fn diff_for_check(
        self: Box<Self>,
        db: &DatabaseConnection,
    ) -> Result<DayCheckDiff, RollupError> {
        if self.succeeded_slices.is_empty() {
            return Ok(DayCheckDiff {
                checked_cells: 0,
                mismatched_cells: 0,
                missing_cells: 0,
                extra_cells: 0,
                skipped_oversize_slices: self.skipped_oversize_slices,
            });
        }
        let existing =
            load_existing_rows::<R::Key, R::Measures, R::Slice, _>(db, &self.succeeded_slices)
                .await?;
        let zero = R::Measures::zero();
        let diff = kxed_utils::algo::diff_keyed_maps(&existing, &self.rows);
        let missing_cells = diff.inserted.values().filter(|val| **val != zero).count();
        let mismatched_cells = diff.updated.len();
        let extra_cells = diff
            .deleted
            .iter()
            .filter(|key| existing.get(*key).is_some_and(|val| *val != zero))
            .count();
        let checked_cells = self.rows.len().max(existing.len());
        Ok(DayCheckDiff {
            checked_cells,
            mismatched_cells,
            missing_cells,
            extra_cells,
            skipped_oversize_slices: self.skipped_oversize_slices,
        })
    }
}

pub(crate) struct TickRecomputeInput<'a> {
    pub(crate) window_start: DateTimeUtc,
    pub(crate) window_end: DateTimeUtc,
    pub(crate) mark_lookback: Duration,
    pub(crate) ledger_row: Option<&'a WindowRow>,
    pub(crate) max_recompute_bytes: usize,
}

#[async_trait]
pub(crate) trait RegisteredRollup: Send + Sync {
    fn name(&self) -> &'static str;
    fn version(&self) -> i32;
    fn rebuildable_from(&self) -> UtcDay;
    fn watch_rules(&self) -> Vec<WatchedTableRule>;

    async fn recompute_tick_in_snapshot(
        &self,
        snapshot: &SnapshotCtx<'_>,
        store: &dyn RollupLedgerStore,
        input: TickRecomputeInput<'_>,
    ) -> Result<Box<dyn RecomputedPayload>, RollupError>;

    async fn recompute_day_in_snapshot(
        &self,
        snapshot: &SnapshotCtx<'_>,
        day: UtcDay,
        max_recompute_bytes: usize,
    ) -> Result<Box<dyn RecomputedPayload>, RollupError>;

    async fn recompute_slice_json_in_snapshot(
        &self,
        snapshot: &SnapshotCtx<'_>,
        slice_json: &str,
    ) -> Result<Box<dyn RecomputedPayload>, RollupError>;
}

pub(crate) fn wrap_registered<R: RollupSpec>(spec: R) -> Arc<dyn RegisteredRollup> {
    Arc::new(TypedRollupAdapter {
        spec: Arc::new(spec),
    })
}

struct TypedRollupAdapter<R: RollupSpec> {
    spec: Arc<R>,
}

#[async_trait]
impl<R: RollupSpec> RegisteredRollup for TypedRollupAdapter<R> {
    fn name(&self) -> &'static str {
        R::NAME
    }

    fn version(&self) -> i32 {
        R::VERSION
    }

    fn rebuildable_from(&self) -> UtcDay {
        self.spec.rebuildable_from()
    }

    fn watch_rules(&self) -> Vec<WatchedTableRule> {
        self.spec
            .sources()
            .into_iter()
            .map(|src| WatchedTableRule {
                rollup: R::NAME.to_owned(),
                table: src.table_name().to_owned(),
                cursor_column: src.cursor_column_name().map(str::to_owned),
                watched_columns: src.watched_column_names(),
            })
            .collect()
    }

    async fn recompute_tick_in_snapshot(
        &self,
        snapshot: &SnapshotCtx<'_>,
        store: &dyn RollupLedgerStore,
        input: TickRecomputeInput<'_>,
    ) -> Result<Box<dyn RecomputedPayload>, RollupError> {
        let mut unique_slices = HashSet::new();
        let mut slices = Vec::new();
        for source in self.spec.sources() {
            for slice in source
                .scan_slices(snapshot, input.window_start, input.window_end)
                .await?
            {
                if unique_slices.insert(slice.clone()) {
                    slices.push(slice);
                }
            }
        }
        let mark_since = Some(sub_duration(input.window_start, input.mark_lookback));
        let marks = store
            .load_marks_within_tx(snapshot.txn(), R::NAME, mark_since, input.window_end)
            .await?;
        for mark in marks {
            match serde_json::from_str::<R::Slice>(&mark.slice_json) {
                Ok(slice) => {
                    if unique_slices.insert(slice.clone()) {
                        slices.push(slice);
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        rollup = R::NAME,
                        mark_id = mark.id,
                        error = %error,
                        "ignoring malformed rollup mark slice_json"
                    );
                }
            }
        }
        let filtered = filter_rebuilding_slices::<R>(slices, input.ledger_row, store).await;
        let outcome =
            recompute_slices_bounded(&*self.spec, snapshot, &filtered, input.max_recompute_bytes)
                .await?;
        Ok(Box::new(TypedRecomputed::<R> {
            rows: outcome.rows,
            succeeded_slices: outcome.succeeded_slices,
            split_batches: outcome.split_count,
            skipped_oversize_slices: outcome.skipped_slices,
        }))
    }

    async fn recompute_day_in_snapshot(
        &self,
        snapshot: &SnapshotCtx<'_>,
        day: UtcDay,
        max_recompute_bytes: usize,
    ) -> Result<Box<dyn RecomputedPayload>, RollupError> {
        let slices = self.spec.day_slices(snapshot, day).await?;
        let outcome =
            recompute_slices_bounded(&*self.spec, snapshot, &slices, max_recompute_bytes).await?;
        Ok(Box::new(TypedRecomputed::<R> {
            rows: outcome.rows,
            succeeded_slices: outcome.succeeded_slices,
            split_batches: outcome.split_count,
            skipped_oversize_slices: outcome.skipped_slices,
        }))
    }

    async fn recompute_slice_json_in_snapshot(
        &self,
        snapshot: &SnapshotCtx<'_>,
        slice_json: &str,
    ) -> Result<Box<dyn RecomputedPayload>, RollupError> {
        let slice: R::Slice = serde_json::from_str(slice_json)
            .map_err(|error| RollupError::invalid(format!("invalid slice JSON: {error}")))?;
        let slices = vec![slice];
        let rows = self.spec.recompute(snapshot, &slices).await?;
        Ok(Box::new(TypedRecomputed::<R> {
            rows,
            succeeded_slices: slices,
            split_batches: 0,
            skipped_oversize_slices: 0,
        }))
    }
}

async fn filter_rebuilding_slices<R: RollupSpec>(
    slices: Vec<R::Slice>,
    ledger_row: Option<&WindowRow>,
    store: &dyn RollupLedgerStore,
) -> Vec<R::Slice> {
    if R::Slice::DAY_COLUMN.is_none() {
        return slices;
    }
    let Some(row) = ledger_row else {
        return slices;
    };
    let (Some(from), Some(next)) = (row.rebuild_from, row.rebuild_next) else {
        return slices;
    };
    if from > next {
        return slices;
    }
    let scope = DoneDayScope::for_rebuild(row.version, from, row.rebuild_after);
    let mut kept = Vec::with_capacity(slices.len());
    for slice in slices {
        let skip = match slice.day() {
            Some(day) if day >= from && day < next => {
                !store.done_days().is_done_scoped(R::NAME, &scope, day).await
                    && !store.done_days().is_done(R::NAME, day).await
            }
            _ => false,
        };
        if !skip {
            kept.push(slice);
        }
    }
    kept
}
