//! 按天重算与每晚重扫的游标挑选、排期与推进辅助。

use super::{RollupEngine, RollupWorkKind, WorkReport};
use crate::rollups::clock::UtcDay;
use crate::rollups::error::RollupError;
use crate::rollups::store::{DoneDayScope, WindowRow};
use sea_orm::prelude::DateTimeUtc;
use std::collections::HashSet;

impl RollupEngine {
    /// 手动为某张汇总表立即排期一次近 `rescan_days` 天的重扫（便于测试与运维显式触发）。
    pub async fn schedule_rescan(
        &self,
        name: &str,
        today: UtcDay,
        now: DateTimeUtc,
    ) -> Result<WindowRow, RollupError> {
        let rollup = self.find_rollup(name)?;
        let from = today
            .sub_days(self.config.rescan_days.saturating_sub(1))
            .max(rollup.rebuildable_from());
        let mut row = self
            .store
            .window_row(name)
            .await?
            .unwrap_or_else(|| WindowRow::empty(name, rollup.version(), now));
        row.rescanned_on = Some(today);
        if from <= today {
            row.rescan_from = Some(from);
            row.rescan_next = Some(today);
        }
        row.updated_at = now;
        self.store.upsert_window(&row).await?;
        Ok(row)
    }

    pub(super) async fn maybe_schedule_nightly_rescan(
        &self,
        now: DateTimeUtc,
    ) -> Result<(), RollupError> {
        let utc = now.to_offset(time::UtcOffset::UTC);
        if utc.hour() < self.config.rescan_hour {
            return Ok(());
        }
        let today = UtcDay::from_datetime(now);
        let windows = self.store.all_window_rows().await?;
        for rollup in &self.rollups {
            let already_today = windows
                .get(rollup.name())
                .and_then(|row| row.rescanned_on)
                .is_some_and(|day| day >= today);
            if !already_today {
                let _ = self.schedule_rescan(rollup.name(), today, now).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn pick_next_day(
        &self,
        now: DateTimeUtc,
        published_at: DateTimeUtc,
        skipped_in_run: &HashSet<(String, RollupWorkKind, UtcDay)>,
        report: &mut WorkReport,
    ) -> Result<Option<(String, RollupWorkKind, WindowRow, UtcDay)>, RollupError> {
        let windows = self.store.all_window_rows().await?;
        for rollup in &self.rollups {
            let Some(mut row) = windows.get(rollup.name()).cloned() else {
                continue;
            };
            if row.version > rollup.version() || !row.has_pending_rebuild() {
                continue;
            }
            if row.rebuild_after.is_some_and(|after| published_at < after) {
                report.waiting_rebuild_after += 1;
                continue;
            }
            if let Some(day) = self
                .advance_over_done_days(&mut row, RollupWorkKind::Rebuild, now)
                .await?
            {
                if skipped_in_run.contains(&(
                    rollup.name().to_owned(),
                    RollupWorkKind::Rebuild,
                    day,
                )) {
                    continue;
                }
                if row.crash_day == Some(day) && row.is_paused_at(now) {
                    report.paused_days += 1;
                    continue;
                }
                return Ok(Some((
                    rollup.name().to_owned(),
                    RollupWorkKind::Rebuild,
                    row,
                    day,
                )));
            }
        }
        for rollup in &self.rollups {
            let Some(mut row) = windows.get(rollup.name()).cloned() else {
                continue;
            };
            if row.version > rollup.version() || !row.has_pending_rescan() {
                continue;
            }
            if let Some(day) = self
                .advance_over_done_days(&mut row, RollupWorkKind::Rescan, now)
                .await?
            {
                if skipped_in_run.contains(&(rollup.name().to_owned(), RollupWorkKind::Rescan, day))
                {
                    continue;
                }
                if row.crash_day == Some(day) && row.is_paused_at(now) {
                    report.paused_days += 1;
                    continue;
                }
                return Ok(Some((
                    rollup.name().to_owned(),
                    RollupWorkKind::Rescan,
                    row,
                    day,
                )));
            }
        }
        Ok(None)
    }

    async fn advance_over_done_days(
        &self,
        row: &mut WindowRow,
        kind: RollupWorkKind,
        now: DateTimeUtc,
    ) -> Result<Option<UtcDay>, RollupError> {
        let (from, mut next, scope) = match kind {
            RollupWorkKind::Rebuild => match (row.rebuild_from, row.rebuild_next) {
                (Some(f), Some(n)) => (
                    f,
                    n,
                    DoneDayScope::for_rebuild(row.version, f, row.rebuild_after),
                ),
                _ => return Ok(None),
            },
            RollupWorkKind::Rescan => match (row.rescan_from, row.rescan_next) {
                (Some(f), Some(n)) => (
                    f,
                    n,
                    DoneDayScope::for_rescan(row.version, f, row.rescanned_on),
                ),
                _ => return Ok(None),
            },
        };
        let mut changed = false;
        while next >= from
            && self
                .store
                .done_days()
                .is_done_scoped(&row.rollup, &scope, next)
                .await
        {
            changed = true;
            match next.prev_day() {
                Some(prev) if prev >= from => next = prev,
                _ => {
                    clear_range_cursor(row, kind);
                    row.updated_at = now;
                    self.store.upsert_window(row).await?;
                    return Ok(None);
                }
            }
        }
        if changed {
            set_next_cursor(row, kind, next);
            row.updated_at = now;
            self.store.upsert_window(row).await?;
        }
        Ok(Some(next))
    }
}

pub(super) fn advance_cursor_past_day(row: &mut WindowRow, kind: RollupWorkKind, day: UtcDay) {
    let from = match kind {
        RollupWorkKind::Rebuild => row.rebuild_from,
        RollupWorkKind::Rescan => row.rescan_from,
    };
    let next = match kind {
        RollupWorkKind::Rebuild => row.rebuild_next,
        RollupWorkKind::Rescan => row.rescan_next,
    };
    if next != Some(day) {
        return;
    }
    match (from, day.prev_day()) {
        (Some(f), Some(prev)) if prev >= f => set_next_cursor(row, kind, prev),
        _ => clear_range_cursor(row, kind),
    }
}

fn clear_range_cursor(row: &mut WindowRow, kind: RollupWorkKind) {
    match kind {
        RollupWorkKind::Rebuild => {
            row.rebuild_from = None;
            row.rebuild_next = None;
            row.rebuild_after = None;
        }
        RollupWorkKind::Rescan => {
            row.rescan_from = None;
            row.rescan_next = None;
        }
    }
}

fn set_next_cursor(row: &mut WindowRow, kind: RollupWorkKind, next: UtcDay) {
    match kind {
        RollupWorkKind::Rebuild => row.rebuild_next = Some(next),
        RollupWorkKind::Rescan => row.rescan_next = Some(next),
    }
}
