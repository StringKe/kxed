//! 账本存储：管理 `rollup_windows` 与 `rollup_marks` 两张表、写锁互斥与并发 `DoneDays` 协调。

mod lock;
mod marks;
mod schema;
mod sql;
mod tables;
mod windows;

pub use lock::{DoneDays, RollupWriteLock, WriteLockGuard};
pub use marks::MarkRow;
pub use tables::RollupTables;
pub use windows::WindowRow;

use crate::rollups::clock::{add_duration, UtcDay};
use crate::rollups::config::{validate_table_prefix, DEFAULT_TABLE_PREFIX};
use crate::rollups::error::RollupError;
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, Statement,
};
use sea_orm::prelude::DateTimeUtc;
use sea_orm_migration::MigrationTrait;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// 全局水位线与元数据在 `rollup_windows` 表中的固定键名。
pub const APP_WINDOW_KEY: &str = "*";
pub const WINDOWS_TABLE_SUFFIX: &str = "rollup_windows";
pub const MARKS_TABLE_SUFFIX: &str = "rollup_marks";

/// 预聚合账本存储抽象：支持默认 SQL 实现 [`RollupStore`] 以及自定义实现注入。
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

/// 预聚合账本存储，封装全局水位线、表口径版本、重算/重扫进度、崩溃熔断与同事务切片标记。
#[derive(Clone)]
pub struct RollupStore {
    db: Arc<DatabaseConnection>,
    prefix: String,
    tables: RollupTables,
    write_lock: RollupWriteLock,
    done_days: DoneDays,
}

impl RollupStore {
    /// 以指定连接与表前缀构造账本存储；前缀不合法时返回配置错误。
    pub fn new(
        db: Arc<DatabaseConnection>,
        prefix: impl Into<String>,
    ) -> Result<Self, RollupError> {
        let prefix = prefix.into();
        validate_table_prefix(&prefix).map_err(RollupError::invalid)?;
        let tables = RollupTables::with_prefix(&prefix)?;
        Ok(Self {
            db,
            prefix: prefix.clone(),
            tables,
            write_lock: RollupWriteLock::new(&prefix),
            done_days: DoneDays::new(&prefix),
        })
    }

    /// 以显式 [`RollupTables`] 构造账本存储；表名非法或重复时返回配置错误。
    pub fn with_tables(
        db: Arc<DatabaseConnection>,
        tables: RollupTables,
    ) -> Result<Self, RollupError> {
        tables.validate()?;
        let lock_ns = tables.lock_namespace();
        let prefix = tables
            .windows
            .strip_suffix(WINDOWS_TABLE_SUFFIX)
            .unwrap_or(&lock_ns)
            .to_owned();
        Ok(Self {
            db,
            prefix: prefix.clone(),
            tables,
            write_lock: RollupWriteLock::new(&lock_ns),
            done_days: DoneDays::new(&lock_ns),
        })
    }

    /// 绑定可选 `CachePlugin` 句柄，为多实例部署提供跨进程分布式写锁与 `DoneDays` 同步。
    #[cfg(feature = "cache")]
    #[must_use]
    pub fn with_cache(mut self, cache: crate::cache::Cache) -> Self {
        self.write_lock = self.write_lock.with_cache(cache.clone());
        self.done_days = self.done_days.with_cache(cache);
        self
    }

    /// 返回建立 `<prefix>rollup_windows` 与 `<prefix>rollup_marks` 两张账本表的 SeaORM 迁移清单。
    /// 传入空串时表名为 `rollup_windows` / `rollup_marks`，默认推荐传入 `DEFAULT_TABLE_PREFIX`（`"kxed_"`）。
    // migrations-manual: RollupStore::migrations(prefix) takes a caller-defined table prefix per store instance
    pub fn migrations(prefix: impl Into<String>) -> Vec<Box<dyn MigrationTrait>> {
        let prefix = prefix.into();
        let tables = RollupTables::with_prefix(&prefix)
            .unwrap_or_else(|_| RollupTables::with_prefix(DEFAULT_TABLE_PREFIX).unwrap());
        schema::migrations(tables)
    }

    /// 返回指定 [`RollupTables`] 的 SeaORM 迁移清单。
    pub fn migrations_for(tables: RollupTables) -> Result<Vec<Box<dyn MigrationTrait>>, RollupError> {
        tables.validate()?;
        Ok(schema::migrations(tables))
    }

    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    pub fn db_arc(&self) -> Arc<DatabaseConnection> {
        self.db.clone()
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub fn tables(&self) -> &RollupTables {
        &self.tables
    }

    pub fn windows_table(&self) -> &str {
        &self.tables.windows
    }

    pub fn marks_table(&self) -> &str {
        &self.tables.marks
    }

    pub fn write_lock(&self) -> &RollupWriteLock {
        &self.write_lock
    }

    pub fn done_days(&self) -> &DoneDays {
        &self.done_days
    }

    /// 校验两张账本表及其核心列存在，不改动数据。
    pub async fn check_tables(&self) -> Result<(), RollupError> {
        let backend = self.db.get_database_backend();
        for sql in schema::probes(&self.tables) {
            self.db
                .execute_raw(Statement::from_string(backend, sql))
                .await
                .map_err(|error| RollupError::database("rollups table probe", &error))?;
        }
        Ok(())
    }

    pub(crate) fn backend(&self) -> DbBackend {
        self.db.get_database_backend()
    }
}

#[async_trait::async_trait]
impl RollupLedgerStore for RollupStore {
    fn db(&self) -> &DatabaseConnection {
        RollupStore::db(self)
    }

    fn db_arc(&self) -> Arc<DatabaseConnection> {
        RollupStore::db_arc(self)
    }

    fn write_lock(&self) -> &RollupWriteLock {
        RollupStore::write_lock(self)
    }

    fn done_days(&self) -> &DoneDays {
        RollupStore::done_days(self)
    }

    async fn check_tables(&self) -> Result<(), RollupError> {
        RollupStore::check_tables(self).await
    }

    async fn window_row(&self, rollup: &str) -> Result<Option<WindowRow>, RollupError> {
        RollupStore::window_row(self, rollup).await
    }

    async fn window_row_within_tx(
        &self,
        txn: &DatabaseTransaction,
        rollup: &str,
    ) -> Result<Option<WindowRow>, RollupError> {
        RollupStore::window_row_within(self, txn, rollup).await
    }

    async fn all_window_rows(&self) -> Result<BTreeMap<String, WindowRow>, RollupError> {
        RollupStore::all_window_rows(self).await
    }

    async fn published_cutoff(&self) -> Result<Option<DateTimeUtc>, RollupError> {
        RollupStore::published_cutoff(self).await
    }

    async fn upsert_window(&self, row: &WindowRow) -> Result<(), RollupError> {
        RollupStore::upsert_window_within(self, self.db(), row).await
    }

    async fn upsert_window_within_tx(
        &self,
        txn: &DatabaseTransaction,
        row: &WindowRow,
    ) -> Result<(), RollupError> {
        RollupStore::upsert_window_within(self, txn, row).await
    }

    async fn record_schema_changed_at(&self, at: DateTimeUtc) -> Result<(), RollupError> {
        RollupStore::record_schema_changed_at(self, at).await
    }

    async fn schedule_rebuild(
        &self,
        rollup: &str,
        code_version: i32,
        from: UtcDay,
        to: UtcDay,
        rebuild_after: DateTimeUtc,
        now: DateTimeUtc,
    ) -> Result<WindowRow, RollupError> {
        RollupStore::schedule_rebuild(self, rollup, code_version, from, to, rebuild_after, now)
            .await
    }

    async fn record_day_crash(
        &self,
        rollup: &str,
        day: UtcDay,
        crash_limit: u32,
        pause_duration: Duration,
        now: DateTimeUtc,
    ) -> Result<(u32, bool), RollupError> {
        RollupStore::record_day_crash(self, rollup, day, crash_limit, pause_duration, now).await
    }

    async fn reset_crash(
        &self,
        rollup: &str,
        day: Option<UtcDay>,
        now: DateTimeUtc,
    ) -> Result<bool, RollupError> {
        RollupStore::reset_crash(self, rollup, day, now).await
    }

    async fn mark_within_tx(
        &self,
        txn: &DatabaseTransaction,
        rollup: &str,
        slice_json: &str,
        created_at: DateTimeUtc,
    ) -> Result<(), RollupError> {
        RollupStore::mark_within(self, txn, rollup, slice_json, created_at).await
    }

    async fn load_marks_within_tx(
        &self,
        txn: &DatabaseTransaction,
        rollup: &str,
        since: Option<DateTimeUtc>,
        until: DateTimeUtc,
    ) -> Result<Vec<MarkRow>, RollupError> {
        RollupStore::load_marks_within(self, txn, rollup, since, until).await
    }

    async fn prune_marks_before(&self, before: DateTimeUtc) -> Result<u64, RollupError> {
        RollupStore::prune_marks_before(self, before).await
    }
}

pub(crate) fn parse_opt_day(raw: Option<String>) -> Result<Option<UtcDay>, RollupError> {
    raw.map(|text| text.parse::<UtcDay>()).transpose()
}
