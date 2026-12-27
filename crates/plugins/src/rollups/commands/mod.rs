//! 增量预聚合运维命令：路径严格遵循 `docs/maintainers/NAMING.md` 第 8 节 `<域> [<子对象>] <动作>` 与动作词白名单。

mod dry_run;

use crate::rollups::clock::UtcDay;
use crate::rollups::{Rollups, RollupsPlugin};
use crate::seaorm::DatabaseCapability;
use kxed_core::command::{Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::sync::Arc;

kxed_core::command_group!("rollups", "Inspect and operate incremental rollups");
kxed_core::command_group!(
    "rollups worker",
    "Run rollup daily backfill and nightly rescan worker"
);
kxed_core::command_group!("rollups crash", "Manage rollup crash circuit breakers");

#[derive(Command)]
#[command(
    name = "rollups status",
    owners = [RollupsPlugin],
    about = "Show the global published cutoff, lag, per-rollup version, rebuild progress and crash pauses"
)]
struct RollupsStatus {}

impl Command for RollupsStatus {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let snapshot = handle(ctx)?.status().await?;
        let mut table = Table::new([
            "rollup",
            "code_version",
            "ledger_version",
            "published_at",
            "rebuild_range",
            "rescan_range",
            "crash_count",
            "paused_until",
        ]);
        for entry in snapshot.tables {
            let rebuild_range = format_day_range(entry.rebuild_from, entry.rebuild_next);
            let rescan_range = format_day_range(entry.rescan_from, entry.rescan_next);
            table.push([
                entry.rollup.into(),
                entry.code_version.into(),
                Cell::opt(entry.ledger_version),
                Cell::opt(entry.published_at.map(|ts| ts.to_string())),
                Cell::opt(rebuild_range),
                Cell::opt(rescan_range),
                entry.crash_count.into(),
                Cell::opt(entry.paused_until.map(|ts| ts.to_string())),
            ]);
        }
        Ok(table.into())
    }
}

#[derive(Command)]
#[command(
    name = "rollups run",
    owners = [RollupsPlugin],
    about = "Execute one incremental rollup tick and advance the published cutoff"
)]
struct RollupsRun {
    #[arg(help = "Preview rollup tick parameters without advancing the cutoff")]
    dry_run: bool,
}

impl Command for RollupsRun {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let rollups = handle(ctx)?;
        if self.dry_run {
            return dry_run::preview_run(&rollups).await;
        }
        let report = rollups.run_tick().await?;
        let record = Record::new()
            .field(
                "published_at",
                Cell::opt(report.published_at.map(|ts| ts.to_string())),
            )
            .field("written_rows", report.total_written_rows)
            .field("recomputed_slices", report.recomputed_slices as u64)
            .field("skipped_ticks", report.skipped_ticks)
            .field("stale_code_version", report.stale_code_version)
            .field("write_transactions", report.write_transactions as u64);
        Ok(record.into())
    }
}

#[derive(Command)]
#[command(
    name = "rollups worker run",
    owners = [RollupsPlugin],
    about = "Run pending daily backfills, version rebuilds, nightly drift rescans and mark pruning"
)]
struct RollupsWorkerRun {
    #[arg(
        long,
        range = 1..=3650,
        help = "Maximum number of days to process in this run"
    )]
    max_days: Option<usize>,
    #[arg(help = "Preview pending rollup worker scope without modifying storage")]
    dry_run: bool,
}

impl Command for RollupsWorkerRun {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let rollups = handle(ctx)?;
        if self.dry_run {
            return dry_run::preview_worker_run(&rollups, self.max_days).await;
        }
        let report = rollups.run_work(self.max_days).await?;
        let record = Record::new()
            .field("processed_days", report.processed_days as u64)
            .field("written_rows", report.written_rows)
            .field("drifted_cells", report.drifted_cells)
            .field("pruned_marks", report.pruned_marks)
            .field("paused_days", report.paused_days as u64)
            .field("skipped_stale_schema", report.skipped_stale_schema)
            .field(
                "skipped_oversize_slices",
                report.skipped_oversize_slices as u64,
            );
        Ok(record.into())
    }
}

#[derive(Command)]
#[command(
    name = "rollups check",
    owners = [RollupsPlugin],
    about = "Recompute a rollup range or slice read-only at the published cutoff and compare against stored cells"
)]
struct RollupsCheck {
    #[arg(help = "Registered rollup name")]
    name: String,
    #[arg(long, value_name = "YYYY-MM-DD", help = "Start UTC day (inclusive)")]
    from: Option<String>,
    #[arg(long, value_name = "YYYY-MM-DD", help = "End UTC day (inclusive)")]
    to: Option<String>,
    #[arg(
        long,
        value_name = "JSON",
        conflicts_with = "from",
        help = "Single serialized slice JSON to verify instead of a day range"
    )]
    slice: Option<String>,
}

impl Command for RollupsCheck {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let rollups = handle(ctx)?;
        let report = match (self.slice, self.from, self.to) {
            (Some(slice_json), None, None) => {
                rollups.check_slice_json(&self.name, &slice_json).await?
            }
            (None, Some(from), Some(to)) => {
                let from_day: UtcDay = from.parse()?;
                let to_day: UtcDay = to.parse()?;
                rollups.check_range(&self.name, from_day, to_day).await?
            }
            _ => {
                return Err(AppErr::new(
                    StatusCode::BAD_REQUEST,
                    "provide either `--from <YYYY-MM-DD> --to <YYYY-MM-DD>` or `--slice <JSON>`",
                )
                .with_code("invalid_rollup_request"));
            }
        };
        let record = Record::new()
            .field("rollup", report.rollup.clone())
            .field("checked_days", report.checked_days as u64)
            .field("checked_cells", report.checked_cells as u64)
            .field("mismatched_cells", report.mismatched_cells as u64)
            .field("missing_cells", report.missing_cells as u64)
            .field("extra_cells", report.extra_cells as u64)
            .field(
                "skipped_oversize_slices",
                report.skipped_oversize_slices as u64,
            )
            .field("clean", report.is_clean());
        if !report.is_clean() {
            let message = match (report.diff_total(), report.skipped_oversize_slices) {
                (diff, skipped) if diff > 0 && skipped > 0 => format!(
                    "rollup `{}` has {diff} drifted cells and {skipped} skipped oversized slices",
                    report.rollup
                ),
                (diff, _) if diff > 0 => {
                    format!("rollup `{}` has {diff} drifted cells", report.rollup)
                }
                (_, skipped) => format!(
                    "rollup `{}` skipped {skipped} oversized slices during check",
                    report.rollup
                ),
            };
            let error = AppErr::new(StatusCode::CONFLICT, message).with_code("database_mismatch");
            return Ok(Output::from(record).interrupted(error));
        }
        Ok(record.into())
    }
}

#[derive(Command)]
#[command(
    name = "rollups refresh",
    owners = [RollupsPlugin],
    destructive,
    about = "Schedule a full daily rebuild range for a rollup (merges with any existing pending rebuild)"
)]
struct RollupsRefresh {
    #[arg(help = "Registered rollup name")]
    name: String,
    #[arg(long, value_name = "YYYY-MM-DD", help = "Start UTC day (inclusive)")]
    from: String,
    #[arg(long, value_name = "YYYY-MM-DD", help = "End UTC day (inclusive)")]
    to: String,
    #[arg(help = "Preview merged rebuild range without scheduling or clearing done days")]
    dry_run: bool,
}

impl Command for RollupsRefresh {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let from_day: UtcDay = self.from.parse()?;
        let to_day: UtcDay = self.to.parse()?;
        let rollups = handle(ctx)?;
        if self.dry_run {
            return dry_run::preview_refresh(&rollups, &self.name, from_day, to_day).await;
        }
        let window = rollups
            .schedule_rebuild(&self.name, from_day, to_day)
            .await?;
        let record = Record::new()
            .field("rollup", window.rollup)
            .field("scheduled", true)
            .field(
                "rebuild_from",
                Cell::opt(window.rebuild_from.map(|d| d.to_string())),
            )
            .field(
                "rebuild_next",
                Cell::opt(window.rebuild_next.map(|d| d.to_string())),
            );
        Ok(record.into())
    }
}

#[derive(Command)]
#[command(
    name = "rollups crash reset",
    owners = [RollupsPlugin],
    destructive,
    about = "Clear the crash counter and 24-hour pause circuit breaker for a rollup"
)]
struct RollupsCrashReset {
    #[arg(help = "Registered rollup name")]
    name: String,
    #[arg(help = "Optional UTC day (YYYY-MM-DD) to match before resetting")]
    day: Option<String>,
    #[arg(help = "Preview crash reset target without modifying storage")]
    dry_run: bool,
}

impl Command for RollupsCrashReset {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let day = self.day.map(|text| text.parse::<UtcDay>()).transpose()?;
        let rollups = handle(ctx)?;
        if self.dry_run {
            return dry_run::preview_crash_reset(&rollups, &self.name, day).await;
        }
        let reset = rollups.reset_crash(&self.name, day).await?;
        let record = Record::new()
            .field("rollup", self.name)
            .field("reset", reset);
        Ok(record.into())
    }
}

pub(super) fn format_day_range(from: Option<UtcDay>, next: Option<UtcDay>) -> Option<String> {
    match (from, next) {
        (Some(f), Some(n)) if f <= n => Some(format!("{f}..={n}")),
        _ => None,
    }
}

fn handle(ctx: &AppCtx) -> Result<Arc<Rollups>, AppErr> {
    DatabaseCapability::require_shared(ctx)?;
    ctx.require_state::<Rollups>()
}
