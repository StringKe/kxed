use super::sql::{build_insert, build_select, decode_window_row, window_columns};
use super::{RollupStore, APP_WINDOW_KEY};
use crate::rollups::clock::{add_duration, datetime_to_micros, UtcDay};
use crate::rollups::error::RollupError;
use sea_orm::prelude::DateTimeUtc;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, OnConflict, Order, Query};
use sea_orm::{ConnectionTrait, Value};
use std::collections::BTreeMap;
use std::time::Duration;

/// `rollup_windows` 账本单行快照。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRow {
    pub rollup: String,
    pub version: i32,
    pub published_at: Option<DateTimeUtc>,
    pub schema_changed_at: Option<DateTimeUtc>,
    pub rescanned_on: Option<UtcDay>,
    pub rebuild_from: Option<UtcDay>,
    pub rebuild_next: Option<UtcDay>,
    pub rebuild_after: Option<DateTimeUtc>,
    pub rescan_from: Option<UtcDay>,
    pub rescan_next: Option<UtcDay>,
    pub crash_count: u32,
    pub crash_day: Option<UtcDay>,
    pub paused_until: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
}

impl WindowRow {
    pub fn empty(rollup: impl Into<String>, version: i32, now: DateTimeUtc) -> Self {
        Self {
            rollup: rollup.into(),
            version,
            published_at: None,
            schema_changed_at: None,
            rescanned_on: None,
            rebuild_from: None,
            rebuild_next: None,
            rebuild_after: None,
            rescan_from: None,
            rescan_next: None,
            crash_count: 0,
            crash_day: None,
            paused_until: None,
            updated_at: now,
        }
    }

    pub fn is_paused_at(&self, now: DateTimeUtc) -> bool {
        self.paused_until.is_some_and(|until| until > now)
    }

    pub fn has_pending_rebuild(&self) -> bool {
        matches!((self.rebuild_from, self.rebuild_next), (Some(from), Some(next)) if from <= next)
    }

    pub fn has_pending_rescan(&self) -> bool {
        matches!((self.rescan_from, self.rescan_next), (Some(from), Some(next)) if from <= next)
    }
}

impl RollupStore {
    /// 读取指定账本行（如 `"*"` 全局行或具体汇总表名）。
    pub async fn window_row(&self, rollup: &str) -> Result<Option<WindowRow>, RollupError> {
        self.window_row_within(self.db(), rollup).await
    }

    /// 在给定连接或事务内读取指定账本行。
    pub async fn window_row_within<C: ConnectionTrait>(
        &self,
        conn: &C,
        rollup: &str,
    ) -> Result<Option<WindowRow>, RollupError> {
        let query = Query::select()
            .columns(window_columns())
            .from(Alias::new(&self.tables.windows))
            .and_where(Expr::col(Alias::new("rollup")).eq(rollup))
            .to_owned();
        let stmt = build_select(conn.get_database_backend(), &query);
        let row = conn
            .query_one_raw(stmt)
            .await
            .map_err(|error| RollupError::database("load rollup window", &error))?;
        row.map(|row| decode_window_row(&row)).transpose()
    }

    /// 读取全部账本行（按 `rollup` 名排序）。
    pub async fn all_window_rows(&self) -> Result<BTreeMap<String, WindowRow>, RollupError> {
        self.all_window_rows_within(self.db()).await
    }

    /// 在给定连接或事务内读取全部账本行。
    pub async fn all_window_rows_within<C: ConnectionTrait>(
        &self,
        conn: &C,
    ) -> Result<BTreeMap<String, WindowRow>, RollupError> {
        let query = Query::select()
            .columns(window_columns())
            .from(Alias::new(&self.tables.windows))
            .order_by(Alias::new("rollup"), Order::Asc)
            .to_owned();
        let stmt = build_select(conn.get_database_backend(), &query);
        let rows = conn
            .query_all_raw(stmt)
            .await
            .map_err(|error| RollupError::database("load all rollup windows", &error))?;
        let mut map = BTreeMap::new();
        for row in rows {
            let decoded = decode_window_row(&row)?;
            map.insert(decoded.rollup.clone(), decoded);
        }
        Ok(map)
    }

    /// 读取全局 `*` 行的发布水位线 `C`。
    pub async fn published_cutoff(&self) -> Result<Option<DateTimeUtc>, RollupError> {
        Ok(self
            .window_row(APP_WINDOW_KEY)
            .await?
            .and_then(|row| row.published_at))
    }

    /// 在事务或连接内 Upsert 一条账本行。
    pub async fn upsert_window_within<C: ConnectionTrait>(
        &self,
        conn: &C,
        row: &WindowRow,
    ) -> Result<(), RollupError> {
        let table = Alias::new(&self.tables.windows);
        let cols = window_columns();
        let update_cols: Vec<Alias> = cols.iter().skip(1).cloned().collect();
        let values: Vec<sea_orm::sea_query::SimpleExpr> = vec![
            Value::from(row.rollup.clone()).into(),
            Value::from(row.version).into(),
            Value::from(row.published_at.map(datetime_to_micros)).into(),
            Value::from(row.schema_changed_at.map(datetime_to_micros)).into(),
            Value::from(row.rescanned_on.map(|d| d.to_string())).into(),
            Value::from(row.rebuild_from.map(|d| d.to_string())).into(),
            Value::from(row.rebuild_next.map(|d| d.to_string())).into(),
            Value::from(row.rebuild_after.map(datetime_to_micros)).into(),
            Value::from(row.rescan_from.map(|d| d.to_string())).into(),
            Value::from(row.rescan_next.map(|d| d.to_string())).into(),
            Value::from(i32::try_from(row.crash_count).unwrap_or(i32::MAX)).into(),
            Value::from(row.crash_day.map(|d| d.to_string())).into(),
            Value::from(row.paused_until.map(datetime_to_micros)).into(),
            Value::from(datetime_to_micros(row.updated_at)).into(),
        ];
        let mut insert = Query::insert();
        insert
            .into_table(table)
            .columns(cols)
            .values_panic(values)
            .on_conflict(
                OnConflict::column(Alias::new("rollup"))
                    .update_columns(update_cols)
                    .to_owned(),
            );
        let stmt = build_insert(conn.get_database_backend(), &insert);
        conn.execute_raw(stmt)
            .await
            .map_err(|error| RollupError::database("upsert rollup window", &error))?;
        Ok(())
    }

    /// 迁移完成后写入全局 `schema_changed_at`，让后续刻度与按天工作跳过早于该时刻的旧结构快照。
    pub async fn record_schema_changed_at(&self, at: DateTimeUtc) -> Result<(), RollupError> {
        let mut app = self
            .window_row(APP_WINDOW_KEY)
            .await?
            .unwrap_or_else(|| WindowRow::empty(APP_WINDOW_KEY, 1, at));
        app.schema_changed_at = Some(at);
        app.updated_at = at;
        self.upsert_window_within(self.db(), &app).await
    }

    /// 排期某张汇总表的按天重算区间，与已排重算自动合并成单个覆盖区间，并设置 `rebuild_after`。
    pub async fn schedule_rebuild(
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
        self.upsert_window_within(self.db(), &row).await?;
        Ok(row)
    }

    /// 记录指定表在某日的失败；同一日累计达到 `crash_limit` 时熔断暂停 `pause_duration`。
    pub async fn record_day_crash(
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
        self.upsert_window_within(self.db(), &row).await?;
        Ok((row.crash_count, paused))
    }

    /// 人工或自动恢复指定表（及可选指定日）的崩溃计数与熔断暂停状态。
    pub async fn reset_crash(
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
        self.upsert_window_within(self.db(), &row).await?;
        Ok(changed)
    }
}
