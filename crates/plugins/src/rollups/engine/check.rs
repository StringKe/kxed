//! 只读核对 `check_range` 与 `check_slice`：在当前发布水位线 `C` 快照下逐日重算并与存值逐格比对，不写入任何数据。

use super::{CheckReport, RollupEngine};
use crate::rollups::clock::UtcDay;
use crate::rollups::error::RollupError;

impl RollupEngine {
    /// 按 `[from, to]` 逐日只读重算并与汇总表存值比对，只累计格数避免整段常驻内存。
    pub async fn check_range(
        &self,
        name: &str,
        from: UtcDay,
        to: UtcDay,
    ) -> Result<CheckReport, RollupError> {
        if from > to {
            return Err(RollupError::invalid(format!(
                "check range `{from}..={to}` is inverted"
            )));
        }
        let rollup = self.find_rollup(name)?;
        let cutoff = self
            .store
            .published_cutoff()
            .await?
            .ok_or(RollupError::CutoffNotPublished)?;
        let dialect = self.snapshot.detect_dialect(self.store.db()).await?;
        let mut report = CheckReport {
            rollup: name.to_owned(),
            ..CheckReport::default()
        };
        for day in UtcDay::iter_ascending(from, to) {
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
            let diff = payload.diff_for_check(self.store.db()).await?;
            report.checked_days += 1;
            report.checked_cells += diff.checked_cells;
            report.mismatched_cells += diff.mismatched_cells;
            report.missing_cells += diff.missing_cells;
            report.extra_cells += diff.extra_cells;
            report.skipped_oversize_slices += diff.skipped_oversize_slices;
        }
        Ok(report)
    }

    /// 按单个切片 JSON 在当前发布水位线 `C` 快照下只读比对，不写入任何数据。
    pub async fn check_slice_json(
        &self,
        name: &str,
        slice_json: &str,
    ) -> Result<CheckReport, RollupError> {
        let rollup = self.find_rollup(name)?;
        let cutoff = self
            .store
            .published_cutoff()
            .await?
            .ok_or(RollupError::CutoffNotPublished)?;
        let dialect = self.snapshot.detect_dialect(self.store.db()).await?;
        let snapshot = self
            .snapshot
            .begin_snapshot(self.store.db(), dialect, cutoff)
            .await?;
        let payload = match rollup
            .recompute_slice_json_in_snapshot(&snapshot.ctx(), slice_json)
            .await
        {
            Ok(payload) => payload,
            Err(error) => {
                let _ = snapshot.abort().await;
                return Err(error);
            }
        };
        let _ = snapshot.finish().await?;
        let diff = payload.diff_for_check(self.store.db()).await?;
        Ok(CheckReport {
            rollup: name.to_owned(),
            checked_days: 0,
            checked_cells: diff.checked_cells,
            mismatched_cells: diff.mismatched_cells,
            missing_cells: diff.missing_cells,
            extra_cells: diff.extra_cells,
            skipped_oversize_slices: diff.skipped_oversize_slices,
        })
    }
}
