//! 四库快照一致读适配器：按 SeaORM 实际 SQL 方言自动选择 TiDB `AS OF TIMESTAMP`、PostgreSQL/MySQL `REPEATABLE READ READ ONLY` 或 SQLite 一致只读事务。

mod session;
#[cfg(test)]
mod tests;

pub use session::{
    NoopSnapshotUsageCollector, SnapshotCtx, SnapshotSession, SnapshotUsage, SnapshotUsageCollector,
};

use crate::rollups::clock::{
    RollupClock, SharedRollupClock, SystemRollupClock, format_sql_timestamp,
};
use crate::rollups::error::RollupError;
use crate::seaorm::SqlDialect;
use sea_orm::prelude::DateTimeUtc;
use sea_orm::{
    AccessMode, ConnectionTrait, DatabaseConnection, DbBackend, IsolationLevel,
    SqliteTransactionMode, Statement, TransactionOptions, TransactionTrait,
};
use std::sync::Arc;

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

    /// 读取数据库物理时钟（TiDB 在事务内走 `CAST((@@tidb_current_ts >> 18) AS SIGNED)`，Postgres 走 `CURRENT_TIMESTAMP`，MySQL 走 `UNIX_TIMESTAMP(NOW(6))`，SQLite 走本机 UTC 时钟）。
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
            SqlDialect::TiDb => query_tidb_physical_now(db).await,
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
                decode_physical_clock_micros("postgres", ts_us)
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
                decode_physical_clock_micros("mysql", ts_us)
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
        let mut tidb_snapshot_guard = None;
        if dialect == SqlDialect::TiDb && self.tidb_as_of_enabled {
            let as_of = tidb_as_of_sql(moment);
            if let Err(error) = txn.execute_unprepared(&as_of).await {
                let fallback = tidb_session_snapshot_sql(moment);
                let guard = crate::seaorm::TidbSnapshotDirtyGuard::enter();
                txn.execute_unprepared(&fallback)
                    .await
                    .map_err(|_| RollupError::database("enable tidb snapshot read", &error))?;
                tidb_snapshot_guard = Some(guard);
            }
        }
        Ok(SnapshotSession::with_dirty_guard(
            txn,
            moment,
            dialect,
            tidb_snapshot_guard,
            self.usage_collector.clone(),
        ))
    }

    pub fn clock(&self) -> &dyn RollupClock {
        &*self.clock
    }
}

/// 生成 TiDB `AS OF TIMESTAMP` 历史读启动语句（依赖连接建连钩子已将会话时区设为 `+00:00`）。
pub fn tidb_as_of_sql(moment: DateTimeUtc) -> String {
    format!(
        "START TRANSACTION READ ONLY AS OF TIMESTAMP '{}'",
        format_sql_timestamp(moment)
    )
}

/// 生成 TiDB 会话级历史快照回退语句（依赖连接建连钩子已将会话时区设为 `+00:00`）。
pub fn tidb_session_snapshot_sql(moment: DateTimeUtc) -> String {
    format!(
        "SET SESSION tidb_snapshot = '{}'",
        format_sql_timestamp(moment)
    )
}

/// TiDB 物理时钟查询（须在事务内执行；TSO 右移 18 位取毫秒并转为有符号整数，避免驱动按无符号列解码 `i64` 失败）。
pub const fn tidb_physical_clock_sql() -> &'static str {
    "SELECT CAST((@@tidb_current_ts >> 18) AS SIGNED) AS ts_ms"
}

/// 在普通事务内读取 TiDB TSO 物理时钟，并在任意退出路径显式结束事务以保持连接池 autocommit 状态干净。
async fn query_tidb_physical_now(db: &DatabaseConnection) -> Result<DateTimeUtc, RollupError> {
    let txn = db
        .begin()
        .await
        .map_err(|error| RollupError::database("begin tidb physical clock tx", &error))?;
    let stmt = Statement::from_string(DbBackend::MySql, tidb_physical_clock_sql());
    let row = match txn.query_one_raw(stmt).await {
        Ok(Some(row)) => row,
        Ok(None) => {
            let _ = txn.rollback().await;
            return Err(RollupError::Storage(
                "tidb clock query returned no row".to_owned(),
            ));
        }
        Err(error) => {
            let _ = txn.rollback().await;
            return Err(RollupError::database("query tidb physical clock", &error));
        }
    };
    let ts_ms = match decode_tidb_ts_ms_column(&row) {
        Ok(ts_ms) => ts_ms,
        Err(error) => {
            let _ = txn.rollback().await;
            return Err(error);
        }
    };
    let moment = match decode_tidb_clock_ms(ts_ms) {
        Ok(moment) => moment,
        Err(error) => {
            let _ = txn.rollback().await;
            return Err(error);
        }
    };
    txn.commit()
        .await
        .map_err(|error| RollupError::database("commit tidb physical clock tx", &error))?;
    Ok(moment)
}

fn decode_tidb_ts_ms_column(row: &sea_orm::QueryResult) -> Result<i64, RollupError> {
    match row.try_get::<i64>("", "ts_ms") {
        Ok(ts_ms) => Ok(ts_ms),
        Err(signed_err) => match row.try_get::<u64>("", "ts_ms") {
            Ok(ts_ms) => i64::try_from(ts_ms).map_err(|_| {
                RollupError::Storage(format!(
                    "tidb physical clock unsigned timestamp overflow: {ts_ms}"
                ))
            }),
            Err(_) => Err(RollupError::database("decode tidb clock", &signed_err)),
        },
    }
}

pub(super) fn decode_tidb_clock_ms(ts_ms: i64) -> Result<DateTimeUtc, RollupError> {
    if ts_ms <= 0 {
        return Err(RollupError::Storage(format!(
            "tidb physical clock returned non-positive timestamp: {ts_ms}"
        )));
    }
    let ts_us = ts_ms.checked_mul(1_000).ok_or_else(|| {
        RollupError::Storage(format!(
            "tidb physical clock timestamp overflowed microseconds: {ts_ms}"
        ))
    })?;
    decode_physical_clock_micros("tidb", ts_us)
}

pub(super) fn decode_physical_clock_micros(
    dialect: &'static str,
    ts_us: i64,
) -> Result<DateTimeUtc, RollupError> {
    if ts_us <= 0 {
        return Err(RollupError::Storage(format!(
            "{dialect} physical clock returned non-positive timestamp: {ts_us}"
        )));
    }
    let ts_ns = i128::from(ts_us) * 1_000;
    let dt = time::OffsetDateTime::from_unix_timestamp_nanos(ts_ns).map_err(|_| {
        RollupError::Storage(format!(
            "{dialect} physical clock timestamp out of range: {ts_us}"
        ))
    })?;
    Ok(DateTimeUtc(dt))
}

/// PostgreSQL UTC 微秒时钟查询。
pub const fn postgres_physical_clock_sql() -> &'static str {
    "SELECT CAST(EXTRACT(EPOCH FROM CURRENT_TIMESTAMP) * 1000000 AS BIGINT) AS ts_us"
}

/// MySQL UTC 微秒时钟查询；`UNIX_TIMESTAMP(NOW(6))` 在任意会话时区下均换算为 UTC Unix 时刻。
pub const fn mysql_physical_clock_sql() -> &'static str {
    "SELECT CAST(UNIX_TIMESTAMP(NOW(6)) * 1000000 AS SIGNED) AS ts_us"
}

/// 返回各数据库方言对应的只读一致事务选项。
/// MySQL 与 TiDB 默认已是 REPEATABLE READ 快照隔离，不再发送 `SET TRANSACTION ISOLATION LEVEL` 或 `READ ONLY`（TiDB Cloud Essential 拒绝前者，TiDB 拒绝后者）。
pub fn transaction_options_for(dialect: SqlDialect) -> TransactionOptions {
    match dialect {
        SqlDialect::Postgres => TransactionOptions {
            isolation_level: Some(IsolationLevel::RepeatableRead),
            access_mode: Some(AccessMode::ReadOnly),
            sqlite_transaction_mode: None,
        },
        SqlDialect::MySql | SqlDialect::TiDb => TransactionOptions::default(),
        SqlDialect::Sqlite => TransactionOptions {
            isolation_level: None,
            access_mode: None,
            sqlite_transaction_mode: Some(SqliteTransactionMode::Deferred),
        },
    }
}
