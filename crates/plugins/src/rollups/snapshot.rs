//! 四库快照一致读适配器：按 SeaORM 实际 SQL 方言自动选择 TiDB `AS OF TIMESTAMP`、PostgreSQL/MySQL `REPEATABLE READ READ ONLY` 或 SQLite 一致只读事务。

use crate::rollups::clock::{
    format_sql_timestamp, micros_to_datetime, RollupClock, SharedRollupClock, SystemRollupClock,
};
use crate::rollups::error::RollupError;
use crate::seaorm::SqlDialect;
use async_trait::async_trait;
use sea_orm::prelude::DateTimeUtc;
use sea_orm::{
    AccessMode, ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend,
    IsolationLevel, SqliteTransactionMode, Statement, TransactionOptions, TransactionTrait,
};
use std::sync::Arc;

/// 快照读期间可采集的数据库资源用量（如 TiDB RU 消耗扩展点）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapshotUsage {
    pub ru_consumption: Option<f64>,
    pub ru_v2_consumption: Option<f64>,
}

/// 快照用量采集扩展 trait；TiDB 生产部署可按需注入 RU 采集实现。
#[async_trait]
pub trait SnapshotUsageCollector: Send + Sync {
    async fn collect(&self, txn: &DatabaseTransaction, dialect: SqlDialect) -> SnapshotUsage;
}

/// 默认用量采集器（无额外开销）。
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopSnapshotUsageCollector;

#[async_trait]
impl SnapshotUsageCollector for NoopSnapshotUsageCollector {
    async fn collect(&self, _txn: &DatabaseTransaction, _dialect: SqlDialect) -> SnapshotUsage {
        SnapshotUsage::default()
    }
}

/// 传给 `RollupSpec::recompute` 与 `day_slices` 的只读一致快照上下文。
pub struct SnapshotCtx<'a> {
    txn: &'a DatabaseTransaction,
    moment: DateTimeUtc,
    dialect: SqlDialect,
}

impl<'a> SnapshotCtx<'a> {
    pub fn new(txn: &'a DatabaseTransaction, moment: DateTimeUtc, dialect: SqlDialect) -> Self {
        Self {
            txn,
            moment,
            dialect,
        }
    }

    /// 只读快照事务连接，用于执行 SeaORM 查询。
    pub fn txn(&self) -> &'a DatabaseTransaction {
        self.txn
    }

    /// 本次快照对应的截至时刻 `C`，口径中判断到期、成熟时均应读取此值而非系统时钟。
    pub fn moment(&self) -> DateTimeUtc {
        self.moment
    }

    /// 当前底层数据库方言。
    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    /// MySQL 与 TiDB 返回 `USE INDEX (<hint>)` 提示，其余方言返回空串。
    pub fn index_hint_clause(&self, index: Option<&str>) -> String {
        match (self.dialect, index) {
            (SqlDialect::MySql | SqlDialect::TiDb, Some(name)) if is_safe_ident(name) => {
                format!(" USE INDEX (`{name}`)")
            }
            _ => String::new(),
        }
    }
}

/// 已开启的只读快照事务句柄，结束时自动释放（TiDB 历史快照会显式清理会话变量）。
pub struct SnapshotSession {
    txn: DatabaseTransaction,
    moment: DateTimeUtc,
    dialect: SqlDialect,
    reset_tidb_snapshot: bool,
    usage_collector: Arc<dyn SnapshotUsageCollector>,
}

impl SnapshotSession {
    pub fn ctx(&self) -> SnapshotCtx<'_> {
        SnapshotCtx::new(&self.txn, self.moment, self.dialect)
    }

    pub fn moment(&self) -> DateTimeUtc {
        self.moment
    }

    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    /// 采集可选用量并提交（只读）释放快照连接。
    pub async fn finish(self) -> Result<SnapshotUsage, RollupError> {
        let usage = self.usage_collector.collect(&self.txn, self.dialect).await;
        if self.reset_tidb_snapshot {
            let _ = self
                .txn
                .execute_unprepared("SET SESSION tidb_snapshot = ''")
                .await;
        }
        self.txn
            .commit()
            .await
            .map_err(|error| RollupError::database("finish rollup snapshot", &error))?;
        Ok(usage)
    }
}

/// 按 SeaORM 连接后端自动适配的四库快照工厂。
#[derive(Clone)]
pub struct SnapshotBackend {
    tidb_as_of_enabled: bool,
    clock: SharedRollupClock,
    force_clock: bool,
    usage_collector: Arc<dyn SnapshotUsageCollector>,
}

impl SnapshotBackend {
    pub fn new(tidb_as_of_enabled: bool) -> Self {
        Self {
            tidb_as_of_enabled,
            clock: Arc::new(SystemRollupClock),
            force_clock: false,
            usage_collector: Arc::new(NoopSnapshotUsageCollector),
        }
    }

    /// 注入自定义时钟（测试或统一时钟源）；启用后所有方言均以此物理时钟为准。
    #[must_use]
    pub fn with_clock(mut self, clock: SharedRollupClock) -> Self {
        self.clock = clock;
        self.force_clock = true;
        self
    }

    /// 注入自定义快照资源用量采集器（例如 TiDB RU 采集）。
    #[must_use]
    pub fn with_usage_collector(mut self, collector: Arc<dyn SnapshotUsageCollector>) -> Self {
        self.usage_collector = collector;
        self
    }

    /// 探测当前连接对应的 SQL 方言。
    pub async fn detect_dialect(&self, db: &DatabaseConnection) -> Result<SqlDialect, RollupError> {
        crate::seaorm::dialect(db)
            .await
            .map_err(|error| RollupError::database("detect rollup dialect", &error))
    }

    /// 读取数据库物理时钟（TiDB 走 `@@tidb_current_ts >> 18`，Postgres 走 `CURRENT_TIMESTAMP`，MySQL 走 `UTC_TIMESTAMP(6)`，SQLite 走本机 UTC 时钟）。
    pub async fn physical_now(
        &self,
        db: &DatabaseConnection,
        dialect: SqlDialect,
    ) -> Result<DateTimeUtc, RollupError> {
        if self.force_clock {
            return Ok(self.clock.now());
        }
        match dialect {
            SqlDialect::Sqlite => Ok(self.clock.now()),
            SqlDialect::TiDb => {
                let stmt = Statement::from_string(DbBackend::MySql, tidb_physical_clock_sql());
                let row = db
                    .query_one_raw(stmt)
                    .await
                    .map_err(|error| RollupError::database("query tidb physical clock", &error))?
                    .ok_or_else(|| {
                        RollupError::Storage("tidb clock query returned no row".to_owned())
                    })?;
                let ts_ms: i64 = row
                    .try_get("", "ts_ms")
                    .map_err(|error| RollupError::database("decode tidb clock", &error))?;
                Ok(micros_to_datetime(ts_ms.saturating_mul(1_000)))
            }
            SqlDialect::Postgres => {
                let stmt =
                    Statement::from_string(DbBackend::Postgres, postgres_physical_clock_sql());
                let row = db
                    .query_one_raw(stmt)
                    .await
                    .map_err(|error| RollupError::database("query postgres clock", &error))?
                    .ok_or_else(|| {
                        RollupError::Storage("postgres clock query returned no row".to_owned())
                    })?;
                let ts_us: i64 = row
                    .try_get("", "ts_us")
                    .map_err(|error| RollupError::database("decode postgres clock", &error))?;
                Ok(micros_to_datetime(ts_us))
            }
            SqlDialect::MySql => {
                let stmt = Statement::from_string(DbBackend::MySql, mysql_physical_clock_sql());
                let row = db
                    .query_one_raw(stmt)
                    .await
                    .map_err(|error| RollupError::database("query mysql clock", &error))?
                    .ok_or_else(|| {
                        RollupError::Storage("mysql clock query returned no row".to_owned())
                    })?;
                let ts_us: i64 = row
                    .try_get("", "ts_us")
                    .map_err(|error| RollupError::database("decode mysql clock", &error))?;
                Ok(micros_to_datetime(ts_us))
            }
        }
    }

    /// 在 `moment` 处开启一致只读快照会话。
    pub async fn begin_snapshot(
        &self,
        db: &DatabaseConnection,
        dialect: SqlDialect,
        moment: DateTimeUtc,
    ) -> Result<SnapshotSession, RollupError> {
        let options = transaction_options_for(dialect);
        let txn = db
            .begin_with_options(options)
            .await
            .map_err(|error| RollupError::database("begin rollup snapshot", &error))?;
        let mut reset_tidb_snapshot = false;
        if dialect == SqlDialect::TiDb && self.tidb_as_of_enabled {
            let as_of = tidb_as_of_sql(moment);
            if let Err(error) = txn.execute_unprepared(&as_of).await {
                let fallback = tidb_session_snapshot_sql(moment);
                txn.execute_unprepared(&fallback)
                    .await
                    .map_err(|_| RollupError::database("enable tidb snapshot read", &error))?;
                reset_tidb_snapshot = true;
            }
        }
        Ok(SnapshotSession {
            txn,
            moment,
            dialect,
            reset_tidb_snapshot,
            usage_collector: self.usage_collector.clone(),
        })
    }

    pub fn clock(&self) -> &dyn RollupClock {
        &*self.clock
    }
}

/// 生成 TiDB `AS OF TIMESTAMP` 历史读启动语句。
pub fn tidb_as_of_sql(moment: DateTimeUtc) -> String {
    format!(
        "START TRANSACTION READ ONLY AS OF TIMESTAMP '{}'",
        format_sql_timestamp(moment)
    )
}

/// 生成 TiDB 会话级历史快照回退语句。
pub fn tidb_session_snapshot_sql(moment: DateTimeUtc) -> String {
    format!(
        "SET SESSION tidb_snapshot = '{}'",
        format_sql_timestamp(moment)
    )
}

/// TiDB 物理时钟查询（TSO 右移 18 位取毫秒）。
pub const fn tidb_physical_clock_sql() -> &'static str {
    "SELECT (@@tidb_current_ts >> 18) AS ts_ms"
}

/// PostgreSQL UTC 微秒时钟查询。
pub const fn postgres_physical_clock_sql() -> &'static str {
    "SELECT CAST(EXTRACT(EPOCH FROM CURRENT_TIMESTAMP) * 1000000 AS BIGINT) AS ts_us"
}

/// MySQL UTC 微秒时钟查询。
pub const fn mysql_physical_clock_sql() -> &'static str {
    "SELECT CAST(UNIX_TIMESTAMP(UTC_TIMESTAMP(6)) * 1000000 AS SIGNED) AS ts_us"
}

/// 返回各数据库方言对应的只读一致事务选项。
pub fn transaction_options_for(dialect: SqlDialect) -> TransactionOptions {
    match dialect {
        SqlDialect::Postgres | SqlDialect::MySql | SqlDialect::TiDb => TransactionOptions {
            isolation_level: Some(IsolationLevel::RepeatableRead),
            access_mode: Some(AccessMode::ReadOnly),
            sqlite_transaction_mode: None,
        },
        SqlDialect::Sqlite => TransactionOptions {
            isolation_level: None,
            access_mode: None,
            sqlite_transaction_mode: Some(SqliteTransactionMode::Deferred),
        },
    }
}

fn is_safe_ident(ident: &str) -> bool {
    !ident.is_empty()
        && ident.len() <= 64
        && ident
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rollups::clock::UtcDay;

    #[test]
    fn tidb_as_of_and_dialect_transaction_options_match_four_backends() {
        let moment = UtcDay::from_ymd(2026, 11, 29).unwrap().start_datetime();
        assert_eq!(
            tidb_as_of_sql(moment),
            "START TRANSACTION READ ONLY AS OF TIMESTAMP '2026-11-29 00:00:00.000000'"
        );
        assert_eq!(
            tidb_physical_clock_sql(),
            "SELECT (@@tidb_current_ts >> 18) AS ts_ms"
        );
        for dialect in [SqlDialect::Postgres, SqlDialect::MySql, SqlDialect::TiDb] {
            let options = transaction_options_for(dialect);
            assert_eq!(
                options.isolation_level,
                Some(IsolationLevel::RepeatableRead)
            );
            assert_eq!(options.access_mode, Some(AccessMode::ReadOnly));
        }
        let sqlite = transaction_options_for(SqlDialect::Sqlite);
        assert_eq!(
            sqlite.sqlite_transaction_mode,
            Some(SqliteTransactionMode::Deferred)
        );
    }
}
