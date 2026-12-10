use super::{DoneDays, MarkRow, RollupWriteLock, WindowRow, APP_WINDOW_KEY};
use crate::rollups::clock::{add_duration, UtcDay};
use crate::rollups::error::RollupError;
use crate::seaorm::sea_orm::{DatabaseConnection, DatabaseTransaction};
use sea_orm::prelude::DateTimeUtc;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// 预聚合账本存储抽象：支持默认 SQL 实现 [`super::RollupStore`] 以及自定义实现注入。
#[async_trait::async_trait]
pub trait RollupLedgerStore: Send + Sync {
    /// 返回用于来源表快照读与目标汇总表写入的 SeaORM 连接。
    fn db(&self) -> &DatabaseConnection;

    /// 返回共享的 SeaORM 连接句柄。
    fn db_arc(&self) -> Arc<DatabaseConnection>;

    /// 返回刻度与按天重算共用的写锁协调器。
    fn write_lock(&self) -> &RollupWriteLock;

    /// 返回并发按天重算协调器。
    fn done_days(&self) -> &DoneDays;

    /// 启动时校验账本存储可用性（SQL 实现探测表与列存在）。
    async fn check_tables(&self) -> Result<(), RollupError>;

    /// 读取指定账本行（如 `"*"` 全局行或具体汇总表名）。
    async fn window_row(&self, rollup: &str) -> Result<Option<WindowRow>, RollupError>;

    /// 在给定业务写事务内读取指定账本行。
    async fn window_row_within_tx(
        &self,
        txn: &DatabaseTransaction,
        rollup: &str,
    ) -> Result<Option<WindowRow>, RollupError>;

    /// 读取全部账本行（按 `rollup` 名排序）。
    async fn all_window_rows(&self) -> Result<BTreeMap<String, WindowRow>, RollupError>;

    /// 读取全局 `*` 行的发布水位线 `C`。
    async fn published_cutoff(&self) -> Result<Option<DateTimeUtc>, RollupError> {
        Ok(self
            .window_row(APP_WINDOW_KEY)
            .await?
            .and_then(|row| row.published_at))
    }

    /// 在默认连接上 Upsert 一条账本行。
    async fn upsert_window(&self, row: &WindowRow) -> Result<(), RollupError>;

    /// 在给定事务内 Upsert 一条账本行。
    async fn upsert_window_within_tx(
        &self,
        txn: &DatabaseTransaction,
        row: &WindowRow,
    ) -> Result<(), RollupError>;

    /// 迁移完成后写入全局 `schema_changed_at`。
    async fn record_schema_changed_at(&self, at: DateTimeUtc) -> Result<(), RollupError> {
        let mut app = self
            .window_row(APP_WINDOW_KEY)
            .await?
            .unwrap_or_else(|| WindowRow::empty(APP_WINDOW_KEY, 1, at));
        app.schema_changed_at = Some(at);
        app.updated_at = at;
        self.upsert_window(&app).await
    }

    /// 排期某张汇总表的按天重算区间。
    async fn schedule_rebuild(
        &self,
        rollup: &str,
        code_version: i32,
        from: UtcDay,
        to: UtcDay,
        rebuild_after: DateTimeUtc,
        now: DateTimeUtc,
    ) -> Result<WindowRow, RollupError> {
        if from > to {
            return Err(RollupError::invalid(format!(
                "rebuild range `{from}..={to}` is inverted"
            )));
        }
        let mut row = self
            .window_row(rollup)
            .await?
            .unwrap_or_else(|| WindowRow::empty(rollup, code_version, now));
        row.rebuild_from = Some(match row.rebuild_from {
            Some(existing) => existing.min(from),
            None => from,
        });
        row.rebuild_next = Some(match row.rebuild_next {
            Some(existing) => existing.max(to),
            None => to,
        });
        row.rebuild_after = Some(match row.rebuild_after {
            Some(existing) => Ord::max(existing, rebuild_after),
            None => rebuild_after,
        });
        row.updated_at = now;
        self.upsert_window(&row).await?;
        Ok(row)
    }

    /// 记录指定表在某日的失败；同一日累计达到 `crash_limit` 时熔断暂停 `pause_duration`。
    async fn record_day_crash(
        &self,
        rollup: &str,
        day: UtcDay,
        crash_limit: u32,
        pause_duration: Duration,
        now: DateTimeUtc,
    ) -> Result<(u32, bool), RollupError> {
        let mut row = self
            .window_row(rollup)
            .await?
            .unwrap_or_else(|| WindowRow::empty(rollup, 1, now));
        if row.crash_day == Some(day) {
            row.crash_count = row.crash_count.saturating_add(1);
        } else {
            row.crash_day = Some(day);
            row.crash_count = 1;
        }
        let paused = row.crash_count >= crash_limit;
        if paused {
            row.paused_until = Some(add_duration(now, pause_duration));
        }
        row.updated_at = now;
        self.upsert_window(&row).await?;
        Ok((row.crash_count, paused))
    }

    /// 恢复指定表（及可选指定日）的崩溃计数与熔断暂停状态。
    async fn reset_crash(
        &self,
        rollup: &str,
        day: Option<UtcDay>,
        now: DateTimeUtc,
    ) -> Result<bool, RollupError> {
        let Some(mut row) = self.window_row(rollup).await? else {
            return Ok(false);
        };
        if let Some(target_day) = day {
            if row.crash_day.is_some() && row.crash_day != Some(target_day) {
                return Ok(false);
            }
        }
        let changed = row.crash_count > 0 || row.paused_until.is_some() || row.crash_day.is_some();
        row.crash_count = 0;
        row.crash_day = None;
        row.paused_until = None;
        row.updated_at = now;
        self.upsert_window(&row).await?;
        Ok(changed)
    }

    /// 与业务写入在同一事务中原子写入待重算切片标记。
    async fn mark_within_tx(
        &self,
        txn: &DatabaseTransaction,
        rollup: &str,
        slice_json: &str,
        created_at: DateTimeUtc,
    ) -> Result<(), RollupError>;

    /// 在快照事务中读取指定汇总表落入 `[since, until)` 的切片标记。
    async fn load_marks_within_tx(
        &self,
        txn: &DatabaseTransaction,
        rollup: &str,
        since: Option<DateTimeUtc>,
        until: DateTimeUtc,
    ) -> Result<Vec<MarkRow>, RollupError>;

    /// 清理早于 `before` 的历史切片标记，返回删除行数。
    async fn prune_marks_before(&self, before: DateTimeUtc) -> Result<u64, RollupError>;
}
