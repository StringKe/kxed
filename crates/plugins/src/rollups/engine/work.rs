//! 按天重算、升版本全量回填与每晚重扫纠偏 `run_work`：支持 `rebuild_after`、`DoneDays` 协调、单日 3 次连崩 24h 熔断与漂移指标上报。

use super::diff::{StagedRow, execute_staged_batch_within};
use super::round::{begin_write_tx, ensure_lock_held};
use super::work_cursor::advance_cursor_past_day;
use super::{RegisteredRollup, RollupEngine, RollupWorkKind, WorkReport};
use crate::rollups::clock::{UtcDay, sub_duration};
use crate::rollups::error::RollupError;
use crate::rollups::metrics;
use crate::rollups::store::{APP_WINDOW_KEY, DoneDayScope, WindowRow, WriteLockGuard};
use kxed_utils::algo::chunk_by_count;
use sea_orm::prelude::DateTimeUtc;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

const WORK_LOCK_TTL: Duration = Duration::from_secs(120);

struct SingleDayOutcome {
    written_rows: u64,
    drifted_cells: u64,
    split_batches: usize,
    skipped_oversize_slices: usize,
    day_complete: bool,
    stale_version: bool,
}

struct DayWorkTask {
    dialect: crate::seaorm::SqlDialect,
    rollup: Arc<dyn RegisteredRollup>,
    kind: RollupWorkKind,
    day: UtcDay,
    initial_cutoff: DateTimeUtc,
    now: DateTimeUtc,
}

impl RollupEngine {
    /// 执行按天重算与每晚重扫纠偏工作：最多处理 `max_days` 天（`None` 表示跑完当前全部待处理天数）。
    pub async fn run_work(&self, max_days: Option<usize>) -> Result<WorkReport, RollupError> {
        let dialect = self.snapshot.detect_dialect(self.store.db()).await?;
        let now = self.snapshot.physical_now(self.store.db(), dialect).await?;
        Box::pin(self.run_work_at(now, max_days)).await
    }

    /// 在指定物理时刻 `now` 运行按天重算与每晚重扫（便于测试确定性验证钟点触发与熔断恢复）。
    pub async fn run_work_at(
        &self,
        now: DateTimeUtc,
        max_days: Option<usize>,
    ) -> Result<WorkReport, RollupError> {
        let pruned_marks = self
            .store
            .prune_marks_before(sub_duration(now, self.config.mark_retention))
            .await?;
        let mut report = WorkReport {
            pruned_marks,
            ..WorkReport::default()
        };

        let app_row = self.store.window_row(APP_WINDOW_KEY).await?;
        let Some(published_at) = app_row.as_ref().and_then(|row| row.published_at) else {
            return Ok(report);
        };
        if let Some(changed_at) = app_row.as_ref().and_then(|row| row.schema_changed_at)
            && published_at <= changed_at
        {
            report.skipped_stale_schema = true;
            return Ok(report);
        }

        self.maybe_schedule_nightly_rescan(now).await?;
        let dialect = self.snapshot.detect_dialect(self.store.db()).await?;
        let limit = max_days.unwrap_or(usize::MAX);
        let mut skipped_in_run: HashSet<(String, RollupWorkKind, UtcDay)> = HashSet::new();
        let mut attempted_days = 0usize;

        while attempted_days < limit {
            let Some((rollup_name, kind, mut window, day)) = self
                .pick_next_day(now, published_at, &skipped_in_run, &mut report)
                .await?
            else {
                break;
            };
            let rollup = self.find_rollup(&rollup_name)?;
            let task = DayWorkTask {
                dialect,
                rollup,
                kind,
                day,
                initial_cutoff: published_at,
                now,
            };
            match Box::pin(self.process_single_day(task, &mut window)).await {
                Ok(day_outcome) => {
                    if day_outcome.stale_version {
                        skipped_in_run.insert((rollup_name, kind, day));
                        continue;
                    }
                    attempted_days += 1;
                    if day_outcome.day_complete {
                        report.processed_days += 1;
                    } else {
                        skipped_in_run.insert((rollup_name, kind, day));
                    }
                    report.written_rows =
                        report.written_rows.saturating_add(day_outcome.written_rows);
                    report.drifted_cells = report
                        .drifted_cells
                        .saturating_add(day_outcome.drifted_cells);
                    report.split_batches = report
                        .split_batches
                        .saturating_add(day_outcome.split_batches);
                    report.skipped_oversize_slices = report
                        .skipped_oversize_slices
                        .saturating_add(day_outcome.skipped_oversize_slices);
                }
                Err(error) => {
                    let (count, paused) = self
                        .store
                        .record_day_crash(
                            &rollup_name,
                            day,
                            self.config.crash_limit,
                            self.config.crash_pause_duration,
                            now,
                        )
                        .await?;
                    if paused {
                        tracing::error!(
                            rollup = %rollup_name,
                            day = %day,
                            crash_count = count,
                            error = %error,
                            "rollups day keeps crashing, paused"
                        );
                    } else {
                        tracing::warn!(
                            rollup = %rollup_name,
                            day = %day,
                            crash_count = count,
                            error = %error,
                            "rollup day recompute failed"
                        );
                    }
                    return Err(error);
                }
            }
        }
        Ok(report)
    }

    async fn process_single_day(
        &self,
        task: DayWorkTask,
        window: &mut WindowRow,
    ) -> Result<SingleDayOutcome, RollupError> {
        let DayWorkTask {
            dialect,
            rollup,
            kind,
            day,
            initial_cutoff,
            now,
        } = task;
        let mut cutoff = initial_cutoff;
        loop {
            let snapshot = self
                .snapshot
                .begin_snapshot(self.store.db(), dialect, cutoff)
                .await?;
            let payload = match rollup
                .recompute_day_in_snapshot(&snapshot.ctx(), day, self.config.max_recompute_bytes)
                .await
            {
                Ok(payload) => payload,
                Err(error) => {
                    let _ = snapshot.abort().await;
                    return Err(error);
                }
            };
            let _ = snapshot.finish().await?;

            let lock = self
                .store
                .write_lock()
                .acquire_for(self.write_lock_wait(), WORK_LOCK_TTL)
                .await?;

            let latest_cutoff = self.store.published_cutoff().await?.unwrap_or(cutoff);
            if latest_cutoff != cutoff {
                lock.release().await;
                cutoff = latest_cutoff;
                continue;
            }

            let prepared = payload.diff_for_write(self.store.db()).await?;

            let fresh_row = self
                .store
                .window_row(&window.rollup)
                .await?
                .unwrap_or_else(|| window.clone());
            if fresh_row.version > rollup.version() {
                lock.release().await;
                tracing::warn!(
                    rollup = rollup.name(),
                    day = %day,
                    ledger_version = fresh_row.version,
                    code_version = rollup.version(),
                    "skipping rollup day write because ledger version is newer than code"
                );
                *window = fresh_row;
                return Ok(SingleDayOutcome {
                    written_rows: 0,
                    drifted_cells: 0,
                    split_batches: prepared.split_batches,
                    skipped_oversize_slices: 0,
                    day_complete: false,
                    stale_version: true,
                });
            }
            let still_valid_after = kind != RollupWorkKind::Rebuild
                || fresh_row.rebuild_after.is_none_or(|after| cutoff >= after);
            let day_complete = prepared.skipped_oversize_slices == 0;
            let advance_progress = still_valid_after && day_complete;
            let done_scope = match kind {
                RollupWorkKind::Rebuild => fresh_row.rebuild_from.map(|from| {
                    DoneDayScope::for_rebuild(fresh_row.version, from, fresh_row.rebuild_after)
                }),
                RollupWorkKind::Rescan => fresh_row.rescan_from.map(|from| {
                    DoneDayScope::for_rescan(fresh_row.version, from, fresh_row.rescanned_on)
                }),
            };

            let mut updated = fresh_row;
            if advance_progress {
                advance_cursor_past_day(&mut updated, kind, day);
                if updated.crash_day == Some(day) {
                    updated.crash_count = 0;
                    updated.crash_day = None;
                    updated.paused_until = None;
                }
                updated.updated_at = now;
            } else if !day_complete {
                tracing::warn!(
                    rollup = rollup.name(),
                    day = %day,
                    skipped_oversize_slices = prepared.skipped_oversize_slices,
                    "keeping rollup day pending because oversized slices were skipped"
                );
            }

            let written = self
                .commit_day_batches(&lock, &prepared.rows, &updated, advance_progress)
                .await;
            lock.release().await;
            let written = written?;

            if advance_progress && let Some(scope) = done_scope {
                self.store
                    .done_days()
                    .mark_done_scoped(rollup.name(), &scope, day)
                    .await;
            }
            metrics::record_written_rows(rollup.name(), written);
            let drifted_cells = if kind == RollupWorkKind::Rescan && written > 0 {
                metrics::record_drift(rollup.name(), written);
                tracing::warn!(
                    rollup = rollup.name(),
                    day = %day,
                    drifted_cells = written,
                    "rollup rescan corrected drifted cells"
                );
                written
            } else {
                0
            };
            *window = updated;
            return Ok(SingleDayOutcome {
                written_rows: written,
                drifted_cells,
                split_batches: prepared.split_batches,
                skipped_oversize_slices: prepared.skipped_oversize_slices,
                day_complete,
                stale_version: false,
            });
        }
    }

    async fn commit_day_batches(
        &self,
        lock: &WriteLockGuard,
        rows: &[StagedRow],
        window: &WindowRow,
        update_ledger: bool,
    ) -> Result<u64, RollupError> {
        let batches = chunk_by_count(rows, self.config.max_rows_per_tx.max(1));
        if batches.is_empty() {
            if update_ledger {
                ensure_lock_held(lock)?;
                let txn = begin_write_tx(self.store.db()).await?;
                self.store.upsert_window_within_tx(&txn, window).await?;
                txn.commit()
                    .await
                    .map_err(|error| RollupError::database("commit empty day progress", &error))?;
            }
            return Ok(0);
        }
        let total_batches = batches.len();
        let mut written = 0u64;
        for (index, batch) in batches.into_iter().enumerate() {
            ensure_lock_held(lock)?;
            let is_last = index + 1 == total_batches;
            let txn = begin_write_tx(self.store.db()).await?;
            execute_staged_batch_within(&txn, batch).await?;
            if is_last && update_ledger {
                self.store.upsert_window_within_tx(&txn, window).await?;
            }
            txn.commit()
                .await
                .map_err(|error| RollupError::database("commit rollup day batch", &error))?;
            written = written.saturating_add(batch.len() as u64);
        }
        Ok(written)
    }
}
