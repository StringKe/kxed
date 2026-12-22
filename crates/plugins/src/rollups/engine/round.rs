//! 实时刻度执行 `run_tick`：在一致快照 `C` 内发现四重变更并重算，持写锁逐格 Diff、按 `max_rows_per_tx` 分批提交，末批推进单一发布水位线 `C` 与口径版本升级。

use super::diff::{execute_staged_batch_within, StagedRow};
use super::{RollupEngine, TickReport};
use crate::rollups::clock::{elapsed_secs, floor_tick, next_tick_after, sub_duration, UtcDay};
use crate::rollups::error::RollupError;
use crate::rollups::metrics;
use crate::rollups::store::{WindowRow, WriteLockGuard, APP_WINDOW_KEY};
use kxed_utils::algo::chunk_by_count;
use sea_orm::prelude::DateTimeUtc;
use sea_orm::{SqliteTransactionMode, TransactionOptions, TransactionTrait};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const ROUND_LOCK_TTL: Duration = Duration::from_secs(120);
const GC_SAFETY_MARGIN: Duration = Duration::from_secs(120);

impl RollupEngine {
    /// 按当前数据库物理时钟与 `tick_interval` / `offset_duration` 自动推进一个实时刻度。
    pub async fn run_tick(&self) -> Result<TickReport, RollupError> {
        let dialect = self.snapshot.detect_dialect(self.store.db()).await?;
        let now = self.snapshot.physical_now(self.store.db(), dialect).await?;
        let cutoff = floor_tick(
            sub_duration(now, self.config.offset_duration),
            self.config.tick_interval,
        );
        self.run_tick_at(cutoff).await
    }

    /// 以显式指定的目标刻度时刻 `target_cutoff` 运行一轮增量发布（常用于确定性测试与手动补刻度）。
    pub async fn run_tick_at(&self, target_cutoff: DateTimeUtc) -> Result<TickReport, RollupError> {
        let started = Instant::now();
        let dialect = self.snapshot.detect_dialect(self.store.db()).await?;
        let now = self.snapshot.physical_now(self.store.db(), dialect).await?;

        let lock = self
            .store
            .write_lock()
            .acquire_for(self.write_lock_wait(), ROUND_LOCK_TTL)
            .await?;

        let result = self
            .run_tick_locked(&lock, dialect, now, target_cutoff, started)
            .await;
        lock.release().await;
        result
    }

    async fn run_tick_locked(
        &self,
        lock: &WriteLockGuard,
        dialect: crate::seaorm::SqlDialect,
        now: DateTimeUtc,
        target_cutoff: DateTimeUtc,
        started: Instant,
    ) -> Result<TickReport, RollupError> {
        let existing_windows = self.store.all_window_rows().await?;
        let app_row = existing_windows.get(APP_WINDOW_KEY);

        for rollup in &self.rollups {
            if let Some(row) = existing_windows.get(rollup.name()) {
                if row.version > rollup.version() {
                    tracing::warn!(
                        rollup = rollup.name(),
                        ledger_version = row.version,
                        code_version = rollup.version(),
                        "skipping rollup tick because ledger version is newer than code"
                    );
                    return Ok(TickReport {
                        published_at: None,
                        skipped_ticks: false,
                        stale_code_version: true,
                        written_rows_by_rollup: BTreeMap::new(),
                        total_written_rows: 0,
                        recomputed_slices: 0,
                        split_batches: 0,
                        skipped_oversize_slices: 0,
                        write_transactions: 0,
                        usage: Default::default(),
                    });
                }
            }
        }

        let last_cutoff = app_row.and_then(|row| row.published_at);
        let schema_changed_at = app_row.and_then(|row| row.schema_changed_at);

        let (cutoff, skipped_ticks) = resolve_effective_cutoff(
            target_cutoff,
            now,
            last_cutoff,
            schema_changed_at,
            self.config.tick_interval,
            self.config.gc_lifetime,
        );

        let window_start = last_cutoff.unwrap_or(DateTimeUtc::UNIX_EPOCH);
        let snapshot = self
            .snapshot
            .begin_snapshot(self.store.db(), dialect, cutoff)
            .await?;

        let mut recomputed_payloads = Vec::with_capacity(self.rollups.len());
        for rollup in &self.rollups {
            let ledger_row = existing_windows.get(rollup.name());
            match rollup
                .recompute_tick_in_snapshot(
                    &snapshot.ctx(),
                    self.store.as_ref(),
                    super::adapter::TickRecomputeInput {
                        window_start,
                        window_end: cutoff,
                        mark_lookback: self.config.mark_lookback,
                        ledger_row,
                        max_recompute_bytes: self.config.max_recompute_bytes,
                    },
                )
                .await
            {
                Ok(payload) => recomputed_payloads.push(payload),
                Err(error) => {
                    let _ = snapshot.abort().await;
                    return Err(error);
                }
            }
        }

        let usage = snapshot.finish().await?;

        let mut all_rows: Vec<StagedRow> = Vec::new();
        let mut written_by_rollup: BTreeMap<String, u64> = BTreeMap::new();
        let mut recomputed_slices = 0usize;
        let mut split_batches = 0usize;
        let mut skipped_oversize_slices = 0usize;

        for payload in recomputed_payloads {
            let prepared = payload.diff_for_write(self.store.db()).await?;
            let count = prepared.rows.len() as u64;
            written_by_rollup.insert(prepared.rollup.clone(), count);
            recomputed_slices = recomputed_slices.saturating_add(prepared.recomputed_slices);
            split_batches = split_batches.saturating_add(prepared.split_batches);
            skipped_oversize_slices =
                skipped_oversize_slices.saturating_add(prepared.skipped_oversize_slices);
            all_rows.extend(prepared.rows);
        }
        let today = UtcDay::from_datetime(cutoff);
        let upgraded_rows = self.build_upgraded_window_rows(&existing_windows, cutoff, today);

        let write_transactions = self
            .commit_tick_batches(lock, &all_rows, app_row, &upgraded_rows, cutoff, now)
            .await?;

        for (rollup, count) in &written_by_rollup {
            metrics::record_written_rows(rollup, *count);
        }
        let elapsed = started.elapsed();
        metrics::record_round_duration(elapsed);
        let lag = elapsed_secs(now, cutoff).max(0);
        metrics::record_lag(Duration::from_secs(u64::try_from(lag).unwrap_or(0)));

        tracing::info!(
            cutoff = %cutoff,
            lag_secs = lag,
            recomputed_slices,
            written_rows = all_rows.len(),
            write_transactions,
            skipped_ticks,
            elapsed_ms = elapsed.as_millis() as u64,
            "rollup tick published"
        );

        Ok(TickReport {
            published_at: Some(cutoff),
            skipped_ticks,
            stale_code_version: false,
            written_rows_by_rollup: written_by_rollup,
            total_written_rows: all_rows.len() as u64,
            recomputed_slices,
            split_batches,
            skipped_oversize_slices,
            write_transactions,
            usage,
        })
    }

    fn build_upgraded_window_rows(
        &self,
        existing: &BTreeMap<String, WindowRow>,
        cutoff: DateTimeUtc,
        today: UtcDay,
    ) -> Vec<WindowRow> {
        let mut updates = Vec::with_capacity(self.rollups.len());
        for rollup in &self.rollups {
            let mut row = existing
                .get(rollup.name())
                .cloned()
                .unwrap_or_else(|| WindowRow::empty(rollup.name(), rollup.version(), cutoff));
            if let Some(prev) = existing.get(rollup.name()) {
                if rollup.version() > prev.version {
                    row.version = rollup.version();
                    let from = rollup.rebuildable_from();
                    if from <= today {
                        row.rebuild_from = Some(match row.rebuild_from {
                            Some(cur) => cur.min(from),
                            None => from,
                        });
                        row.rebuild_next = Some(match row.rebuild_next {
                            Some(cur) => cur.max(today),
                            None => today,
                        });
                    }
                }
            }
            row.published_at = Some(cutoff);
            row.updated_at = cutoff;
            updates.push(row);
        }
        updates
    }

    async fn commit_tick_batches(
        &self,
        lock: &WriteLockGuard,
        all_rows: &[StagedRow],
        existing_app: Option<&WindowRow>,
        rollup_rows: &[WindowRow],
        cutoff: DateTimeUtc,
        now: DateTimeUtc,
    ) -> Result<usize, RollupError> {
        let mut app = existing_app
            .cloned()
            .unwrap_or_else(|| WindowRow::empty(APP_WINDOW_KEY, 1, now));
        app.published_at = Some(cutoff);
        app.updated_at = now;

        let batches = chunk_by_count(all_rows, self.config.max_rows_per_tx.max(1));
        if batches.is_empty() {
            ensure_lock_held(lock)?;
            let txn = begin_write_tx(self.store.db()).await?;
            for row in rollup_rows {
                self.store.upsert_window_within_tx(&txn, row).await?;
            }
            self.store.upsert_window_within_tx(&txn, &app).await?;
            txn.commit()
                .await
                .map_err(|error| RollupError::database("commit empty rollup tick", &error))?;
            return Ok(1);
        }

        let total_batches = batches.len();
        for (index, batch) in batches.into_iter().enumerate() {
            ensure_lock_held(lock)?;
            let is_last = index + 1 == total_batches;
            let txn = begin_write_tx(self.store.db()).await?;
            execute_staged_batch_within(&txn, batch).await?;
            if is_last {
                for row in rollup_rows {
                    self.store.upsert_window_within_tx(&txn, row).await?;
                }
                self.store.upsert_window_within_tx(&txn, &app).await?;
            }
            txn.commit()
                .await
                .map_err(|error| RollupError::database("commit rollup tick batch", &error))?;
        }
        Ok(total_batches)
    }
}

pub(super) fn ensure_lock_held(lock: &WriteLockGuard) -> Result<(), RollupError> {
    if lock.is_lost() {
        Err(RollupError::Busy(
            "rollup write lock lease was lost".to_owned(),
        ))
    } else {
        Ok(())
    }
}

fn resolve_effective_cutoff(
    target_cutoff: DateTimeUtc,
    now: DateTimeUtc,
    last_cutoff: Option<DateTimeUtc>,
    schema_changed_at: Option<DateTimeUtc>,
    tick_interval: Duration,
    gc_lifetime: Duration,
) -> (DateTimeUtc, bool) {
    let mut cutoff = target_cutoff;
    let mut skipped = false;
    if let Some(changed_at) = schema_changed_at {
        if cutoff <= changed_at {
            cutoff = next_tick_after(changed_at, tick_interval);
            skipped = true;
        }
    }
    let gc_budget = gc_lifetime.saturating_sub(GC_SAFETY_MARGIN);
    if !gc_budget.is_zero() {
        if let Some(prev) = last_cutoff {
            let lag_secs = elapsed_secs(now, prev).max(0) as u64;
            let target_lag_secs = elapsed_secs(now, cutoff).max(0) as u64;
            if lag_secs > gc_budget.as_secs() && target_lag_secs > gc_budget.as_secs() {
                cutoff = floor_tick(now, tick_interval);
                skipped = true;
            }
        }
    }
    if let Some(prev) = last_cutoff {
        if cutoff < prev {
            cutoff = prev;
        }
    }
    (cutoff, skipped)
}

pub(super) async fn begin_write_tx(
    db: &sea_orm::DatabaseConnection,
) -> Result<sea_orm::DatabaseTransaction, RollupError> {
    let options = TransactionOptions {
        sqlite_transaction_mode: (db.get_database_backend() == sea_orm::DbBackend::Sqlite)
            .then_some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    db.begin_with_options(options)
        .await
        .map_err(|error| RollupError::database("begin rollup write transaction", &error))
}
