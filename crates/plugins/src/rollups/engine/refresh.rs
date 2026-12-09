//! 业务测试同步刷新助手：无需启动后台调度循环，直接同步重算切片、逐格 Diff 写入并发布水位线 `C`。

use super::diff::{compute_cell_diff, load_existing_rows, upsert_typed_rows_within};
use super::round::begin_write_tx;
use crate::rollups::clock::UtcDay;
use crate::rollups::error::RollupError;
use crate::rollups::model::RollupSpec;
use crate::rollups::snapshot::SnapshotBackend;
use crate::rollups::store::{RollupLedgerStore, WindowRow, APP_WINDOW_KEY};
use sea_orm::prelude::DateTimeUtc;

/// 同步刷新指定切片集合并推进全局与该表水位线至 `cutoff`，返回净写入行数。
pub async fn refresh_rollup_slices<R: RollupSpec>(
    spec: &R,
    store: &(impl RollupLedgerStore + ?Sized),
    slices: &[R::Slice],
    cutoff: DateTimeUtc,
) -> Result<u64, RollupError> {
    let backend = SnapshotBackend::new(false);
    let dialect = backend.detect_dialect(store.db()).await?;
    let snapshot = backend.begin_snapshot(store.db(), dialect, cutoff).await?;
    let recomputed = match spec.recompute(&snapshot.ctx(), slices).await {
        Ok(recomputed) => recomputed,
        Err(error) => {
            let _ = snapshot.abort().await;
            return Err(error);
        }
    };
    let _ = snapshot.finish().await?;

    let existing =
        load_existing_rows::<R::Key, R::Measures, R::Slice, _>(store.db(), slices).await?;
    let changes = compute_cell_diff(&existing, &recomputed);

    let txn = begin_write_tx(store.db()).await?;
    let written = upsert_typed_rows_within(&txn, &changes).await?;
    let mut table_row = store
        .window_row_within_tx(&txn, R::NAME)
        .await?
        .unwrap_or_else(|| WindowRow::empty(R::NAME, R::VERSION, cutoff));
    table_row.version = R::VERSION;
    table_row.published_at = Some(cutoff);
    table_row.updated_at = cutoff;
    store.upsert_window_within_tx(&txn, &table_row).await?;

    let mut app_row = store
        .window_row_within_tx(&txn, APP_WINDOW_KEY)
        .await?
        .unwrap_or_else(|| WindowRow::empty(APP_WINDOW_KEY, 1, cutoff));
    app_row.published_at = Some(cutoff);
    app_row.updated_at = cutoff;
    store.upsert_window_within_tx(&txn, &app_row).await?;
    txn.commit()
        .await
        .map_err(|error| RollupError::database("commit refresh_rollup", &error))?;
    Ok(written)
}

/// 同步刷新指定 UTC 日的全部切片并发布水位线 `cutoff`，返回净写入行数。
pub async fn refresh_rollup_day<R: RollupSpec>(
    spec: &R,
    store: &(impl RollupLedgerStore + ?Sized),
    day: UtcDay,
    cutoff: DateTimeUtc,
) -> Result<u64, RollupError> {
    let backend = SnapshotBackend::new(false);
    let dialect = backend.detect_dialect(store.db()).await?;
    let snapshot = backend.begin_snapshot(store.db(), dialect, cutoff).await?;
    let slices = match spec.day_slices(&snapshot.ctx(), day).await {
        Ok(slices) => slices,
        Err(error) => {
            let _ = snapshot.abort().await;
            return Err(error);
        }
    };
    let _ = snapshot.finish().await?;
    refresh_rollup_slices(spec, store, &slices, cutoff).await
}

/// 便捷别名：直接按单个 UTC 日或切片集合刷新汇总并发布 `cutoff`。
pub async fn refresh_rollup<R: RollupSpec>(
    spec: &R,
    store: &(impl RollupLedgerStore + ?Sized),
    slices: &[R::Slice],
    cutoff: DateTimeUtc,
) -> Result<u64, RollupError> {
    refresh_rollup_slices(spec, store, slices, cutoff).await
}
