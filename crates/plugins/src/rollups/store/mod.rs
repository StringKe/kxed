//! 账本存储：管理 `<prefix>rollup_windows` 与 `<prefix>rollup_marks` 两张表、写锁互斥与并发 `DoneDays` 协调。

mod lock;
mod marks;
mod schema;
mod sql;
mod windows;

pub use lock::{DoneDays, RollupWriteLock, WriteLockGuard};
pub use marks::MarkRow;
pub use windows::WindowRow;

use crate::rollups::clock::UtcDay;
use crate::rollups::config::{validate_table_prefix, DEFAULT_TABLE_PREFIX};
use crate::rollups::error::RollupError;
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use sea_orm_migration::MigrationTrait;
use std::sync::Arc;

/// 全局水位线与元数据在 `rollup_windows` 表中的固定键名。
pub const APP_WINDOW_KEY: &str = "*";
pub const WINDOWS_TABLE_SUFFIX: &str = "rollup_windows";
pub const MARKS_TABLE_SUFFIX: &str = "rollup_marks";

/// 预聚合账本存储，封装全局水位线、表口径版本、重算/重扫进度、崩溃熔断与同事务切片标记。
#[derive(Clone)]
pub struct RollupStore {
    db: Arc<DatabaseConnection>,
    prefix: String,
    windows_table: String,
    marks_table: String,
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
        let windows_table = format!("{prefix}{WINDOWS_TABLE_SUFFIX}");
        let marks_table = format!("{prefix}{MARKS_TABLE_SUFFIX}");
        Ok(Self {
            db,
            prefix: prefix.clone(),
            windows_table,
            marks_table,
            write_lock: RollupWriteLock::new(&prefix),
            done_days: DoneDays::new(&prefix),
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
        let safe_prefix = match validate_table_prefix(&prefix) {
            Ok(()) => prefix,
            Err(_) => DEFAULT_TABLE_PREFIX.to_owned(),
        };
        schema::migrations(safe_prefix)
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

    pub fn windows_table(&self) -> &str {
        &self.windows_table
    }

    pub fn marks_table(&self) -> &str {
        &self.marks_table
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
        for sql in schema::probes(&self.windows_table, &self.marks_table) {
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

pub(crate) fn parse_opt_day(raw: Option<String>) -> Result<Option<UtcDay>, RollupError> {
    raw.map(|text| text.parse::<UtcDay>()).transpose()
}
