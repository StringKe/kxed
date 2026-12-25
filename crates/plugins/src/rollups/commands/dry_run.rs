//! `rollups run|worker run|refresh|crash reset --dry-run` 的只读预演：只读账本快照与参数校验，不落盘、不推进水位线。

use super::format_day_range;
use crate::rollups::clock::UtcDay;
use crate::rollups::{RollupError, Rollups};
use kxed_core::AppErr;
use kxed_core::command::{Cell, Output, Record};

pub(super) async fn preview_run(rollups: &Rollups) -> Result<Output, AppErr> {
    let snap = rollups.status().await?;
    Ok(Record::new()
        .field("dry_run", true)
        .field("would_run", true)
        .field("rollups", snap.tables.len() as u64)
        .field(
            "published_at",
            Cell::opt(snap.published_at.map(|ts| ts.to_string())),
        )
        .field("lag_secs", Cell::opt(snap.lag_secs))
        .note("dry-run: rollup tick was not executed")
        .into())
}

pub(super) async fn preview_worker_run(
    rollups: &Rollups,
    max_days: Option<usize>,
) -> Result<Output, AppErr> {
    let snap = rollups.status().await?;
    let rebuilds = snap
        .tables
        .iter()
        .filter(|e| format_day_range(e.rebuild_from, e.rebuild_next).is_some())
        .count() as u64;
    let rescans = snap
        .tables
        .iter()
        .filter(|e| format_day_range(e.rescan_from, e.rescan_next).is_some())
        .count() as u64;
    Ok(Record::new()
        .field("dry_run", true)
        .field("would_run", true)
        .field("max_days", Cell::opt(max_days.map(|d| d as u64)))
        .field("rollups", snap.tables.len() as u64)
        .field("pending_rebuilds", rebuilds)
        .field("pending_rescans", rescans)
        .note("dry-run: rollup worker was not executed")
        .into())
}

pub(super) async fn preview_refresh(
    rollups: &Rollups,
    name: &str,
    from: UtcDay,
    to: UtcDay,
) -> Result<Output, AppErr> {
    if from > to {
        return Err(
            RollupError::invalid(format!("rebuild range `{from}..={to}` is inverted")).into(),
        );
    }
    let snap = rollups.status().await?;
    let entry = snap
        .tables
        .into_iter()
        .find(|e| e.rollup == name)
        .ok_or_else(|| RollupError::NotFound(name.to_owned()))?;
    let merged_from = entry.rebuild_from.map_or(from, |cur| cur.min(from));
    let merged_next = entry.rebuild_next.map_or(to, |cur| cur.max(to));
    Ok(Record::new()
        .field("dry_run", true)
        .field("rollup", entry.rollup)
        .field("would_schedule", true)
        .field("rebuild_from", merged_from.to_string())
        .field("rebuild_next", merged_next.to_string())
        .note("dry-run: rebuild range was not scheduled")
        .into())
}

pub(super) async fn preview_crash_reset(
    rollups: &Rollups,
    name: &str,
    day: Option<UtcDay>,
) -> Result<Output, AppErr> {
    let snap = rollups.status().await?;
    let entry = snap
        .tables
        .into_iter()
        .find(|e| e.rollup == name)
        .ok_or_else(|| RollupError::NotFound(name.to_owned()))?;
    let would_reset = entry.crash_count > 0 || entry.paused_until.is_some();
    Ok(Record::new()
        .field("dry_run", true)
        .field("rollup", entry.rollup)
        .field("day", Cell::opt(day.map(|d| d.to_string())))
        .field("would_reset", would_reset)
        .field("crash_count", entry.crash_count)
        .field(
            "paused_until",
            Cell::opt(entry.paused_until.map(|ts| ts.to_string())),
        )
        .note("dry-run: crash circuit breaker was not reset")
        .into())
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::{preview_crash_reset, preview_refresh, preview_run, preview_worker_run};
    use crate::rollups::{RollupEngine, RollupStore, Rollups, RollupsConfig, SnapshotBackend};
    use kxed_core::command::Output;
    use sea_orm::Database;
    use sea_orm_migration::SchemaManager;
    use serde_json::json;
    use std::sync::Arc;

    fn assert_dry_run_note(output: &Output) {
        let Output::Record(rec) = output.body() else {
            panic!("expected record");
        };
        assert!(rec.notes().iter().any(|n| n.starts_with("dry-run:")));
    }

    #[tokio::test]
    async fn rollups_commands_dry_run_preview_without_mutating_ledger() {
        let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
        let cfg = RollupsConfig::default();
        let store = RollupStore::new(db, &cfg.table_prefix).unwrap();
        let mgr = SchemaManager::new(store.db());
        for m in RollupStore::migrations(&cfg.table_prefix) {
            m.up(&mgr).await.unwrap();
        }
        let rollups = Rollups::new(RollupEngine::new(
            store.clone(),
            cfg,
            SnapshotBackend::new(false),
        ));

        let run = preview_run(&rollups).await.unwrap();
        assert_eq!(run.to_json()["dry_run"], json!(true));
        assert_eq!(run.to_json()["would_run"], json!(true));
        assert_dry_run_note(&run);

        let worker = preview_worker_run(&rollups, Some(7)).await.unwrap();
        assert_eq!(worker.to_json()["dry_run"], json!(true));
        assert_eq!(worker.to_json()["would_run"], json!(true));
        assert_eq!(worker.to_json()["max_days"], json!(7));
        assert_dry_run_note(&worker);

        let from = "2026-01-05".parse().unwrap();
        let to = "2026-01-01".parse().unwrap();
        assert!(
            preview_refresh(&rollups, "missing", from, to)
                .await
                .is_err()
        );
        assert!(
            preview_refresh(&rollups, "missing", to, from)
                .await
                .is_err()
        );
        assert!(
            preview_crash_reset(&rollups, "missing", None)
                .await
                .is_err()
        );

        // Ledger remains untouched.
        assert_eq!(store.published_cutoff().await.unwrap(), None);
        assert!(store.all_window_rows().await.unwrap().is_empty());
    }
}
