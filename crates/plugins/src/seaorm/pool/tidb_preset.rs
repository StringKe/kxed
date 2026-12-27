//! TiDB 专用命名连接池的会话预设（建连与重连时设置并读回校验 `READ COMMITTED`；`tidb_pessimistic_txn_fair_locking` 无权限或不存在时只预设隔离级别）。
//! 不修改任何数据库全局变量；校验失败时按配置明确拒绝连接或退回逐笔设置。

use super::dialect::{
    MYSQL_DIALECT_MYSQL, MYSQL_DIALECT_TIDB, MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING,
    MYSQL_DIALECT_UNKNOWN, classify_mysql_dialect,
};
use crate::seaorm::config::{TiDbSessionPresetConfig, TiDbSessionPresetFailurePolicy};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

pub(crate) const TIDB_PRESET_ISOLATION_SET_SQL: &str =
    "SET SESSION transaction_isolation = 'READ-COMMITTED'";
pub(crate) const TIDB_PRESET_FAIR_LOCKING_SET_SQL: &str =
    "SET SESSION tidb_pessimistic_txn_fair_locking = OFF";
pub(crate) const TIDB_PRESET_VERIFY_SQL: &str = "SELECT CAST(@@version AS CHAR) AS version, CAST(@@SESSION.transaction_isolation AS CHAR) AS isolation, CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED) AS fair_locking";
pub(crate) const TIDB_PRESET_VERIFY_ISOLATION_SQL: &str = "SELECT CAST(@@version AS CHAR) AS version, CAST(@@SESSION.transaction_isolation AS CHAR) AS isolation";
const MYSQL_DIALECT_PROBE_SQL: &str = "SELECT CAST(@@version AS CHAR)";
const MYSQL_UNKNOWN_SYSTEM_VARIABLE: u16 = 1193;
const MYSQL_RESTRICTED_VARIABLE: u16 = 1227;

/// TiDB Cloud 等环境的普通账号没有 `RESTRICTED_VARIABLES_ADMIN`，公平锁变量既读不到也设不了，预设只保留隔离级别。
fn fair_locking_restricted(error: &sea_orm::SqlxError) -> bool {
    match error {
        sea_orm::SqlxError::Database(db) => db
            .try_downcast_ref::<sea_orm::sqlx::mysql::MySqlDatabaseError>()
            .is_some_and(|e| {
                matches!(
                    e.number(),
                    MYSQL_UNKNOWN_SYSTEM_VARIABLE | MYSQL_RESTRICTED_VARIABLE
                )
            }),
        _ => false,
    }
}

const STATE_DISABLED: u8 = 0;
const STATE_PENDING: u8 = 1;
const STATE_ACTIVE: u8 = 2;
const STATE_FALLBACK: u8 = 3;

/// 连接池级 TiDB 会话预设运行态；与 `after_connect` 和事务开启入口共享，零锁原子读取稳态。
pub(crate) struct TidbPresetRuntime {
    policy: Option<TiDbSessionPresetFailurePolicy>,
    state: AtomicU8,
    last_reject_reason: Mutex<Option<String>>,
}

impl TidbPresetRuntime {
    pub(crate) fn new(config: TiDbSessionPresetConfig) -> Self {
        Self {
            policy: config.enabled.then_some(config.on_failure),
            state: AtomicU8::new(if config.enabled {
                STATE_PENDING
            } else {
                STATE_DISABLED
            }),
            last_reject_reason: Mutex::new(None),
        }
    }

    pub(crate) fn disabled() -> Self {
        Self::new(TiDbSessionPresetConfig::default())
    }

    pub(crate) const fn is_enabled(&self) -> bool {
        self.policy.is_some()
    }

    pub(crate) fn is_active(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_ACTIVE
    }

    /// 仅从 `PENDING` 升级为 `ACTIVE`；一旦降级至 `FALLBACK`，池中可能混有未预设连接，不再自动切回 `ACTIVE`。
    fn mark_verified(&self) {
        let _ = self.state.compare_exchange(
            STATE_PENDING,
            STATE_ACTIVE,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        if let Ok(mut guard) = self.last_reject_reason.lock() {
            *guard = None;
        }
    }

    fn mark_fallback(&self) {
        self.state.store(STATE_FALLBACK, Ordering::Release);
    }

    fn record_reject_reason(&self, reason: &str) {
        if let Ok(mut guard) = self.last_reject_reason.lock() {
            *guard = Some(reason.to_owned());
        }
    }

    pub(crate) fn last_reject_reason(&self) -> Option<String> {
        self.last_reject_reason
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }
}

pub(crate) fn enrich_reject_error(
    error: sea_orm::DbErr,
    runtime: &TidbPresetRuntime,
) -> sea_orm::DbErr {
    let is_pool_timeout = matches!(
        &error,
        sea_orm::DbErr::Conn(sea_orm::RuntimeErr::SqlxError(sqlx))
        | sea_orm::DbErr::Query(sea_orm::RuntimeErr::SqlxError(sqlx))
        | sea_orm::DbErr::Exec(sea_orm::RuntimeErr::SqlxError(sqlx))
            if matches!(sqlx.as_ref(), sea_orm::SqlxError::PoolTimedOut)
    );
    if is_pool_timeout && let Some(reason) = runtime.last_reject_reason() {
        return sea_orm::DbErr::Conn(sea_orm::RuntimeErr::Internal(format!(
            "tidb session preset rejected: {reason}"
        )));
    }
    error
}

pub(crate) fn is_read_committed(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.eq_ignore_ascii_case("READ-COMMITTED") || trimmed.eq_ignore_ascii_case("READ COMMITTED")
}

/// 在建连与重连时设置并读回校验 TiDB 会话预设；传输/连接错误直接向上传播，数据库拒绝或读回不符按配置策略处置。
pub(crate) async fn apply_and_verify(
    connection: &mut sea_orm::sqlx::MySqlConnection,
    dialect: &AtomicU8,
    runtime: &TidbPresetRuntime,
) -> Result<(), sea_orm::SqlxError> {
    use sea_orm::sqlx::Row;

    let Some(policy) = runtime.policy else {
        return Ok(());
    };
    if let Err(error) = sea_orm::sqlx::raw_sql(TIDB_PRESET_ISOLATION_SET_SQL)
        .execute(&mut *connection)
        .await
    {
        return match error {
            sea_orm::SqlxError::Database(db_err) => {
                handle_failure(
                    connection,
                    dialect,
                    runtime,
                    policy,
                    format!("SET SESSION transaction_isolation failed: {db_err}"),
                )
                .await
            }
            other => Err(other),
        };
    }
    let fair_locking_set = match sea_orm::sqlx::raw_sql(TIDB_PRESET_FAIR_LOCKING_SET_SQL)
        .execute(&mut *connection)
        .await
    {
        Ok(_) => true,
        Err(error) if fair_locking_restricted(&error) => false,
        Err(sea_orm::SqlxError::Database(db_err)) => {
            return handle_failure(
                connection,
                dialect,
                runtime,
                policy,
                format!("SET SESSION tidb_pessimistic_txn_fair_locking failed: {db_err}"),
            )
            .await;
        }
        Err(other) => return Err(other),
    };

    let verify_sql = if fair_locking_set {
        TIDB_PRESET_VERIFY_SQL
    } else {
        TIDB_PRESET_VERIFY_ISOLATION_SQL
    };
    let row = match sea_orm::sqlx::raw_sql(verify_sql)
        .fetch_one(&mut *connection)
        .await
    {
        Ok(row) => row,
        Err(sea_orm::SqlxError::Database(db_err)) => {
            return handle_failure(
                connection,
                dialect,
                runtime,
                policy,
                format!("readback verification query failed: {db_err}"),
            )
            .await;
        }
        Err(other) => return Err(other),
    };

    let version = row.try_get::<String, _>(0)?;
    let isolation = row.try_get::<String, _>(1)?;
    let fair_locking = if fair_locking_set {
        Some(row.try_get::<i64, _>(2)?)
    } else {
        None
    };
    let classified = classify_mysql_dialect(&version);
    if classified == MYSQL_DIALECT_TIDB {
        if fair_locking_set {
            let _ = dialect.compare_exchange(
                MYSQL_DIALECT_UNKNOWN,
                MYSQL_DIALECT_TIDB,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        } else {
            dialect.store(MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING, Ordering::Release);
        }
    } else {
        dialect.store(MYSQL_DIALECT_MYSQL, Ordering::Release);
    }

    if classified != MYSQL_DIALECT_TIDB {
        return handle_failure(
            connection,
            dialect,
            runtime,
            policy,
            format!("server version `{version}` is not TiDB"),
        )
        .await;
    }
    if !is_read_committed(&isolation) {
        return handle_failure(
            connection,
            dialect,
            runtime,
            policy,
            format!(
                "transaction_isolation readback mismatch: expected READ-COMMITTED, got `{isolation}`"
            ),
        )
        .await;
    }
    if let Some(fair_locking) = fair_locking
        && fair_locking != 0
    {
        return handle_failure(
            connection,
            dialect,
            runtime,
            policy,
            format!(
                "tidb_pessimistic_txn_fair_locking readback mismatch: expected 0 (OFF), got {fair_locking}"
            ),
        )
        .await;
    }

    runtime.mark_verified();
    Ok(())
}

async fn handle_failure(
    connection: &mut sea_orm::sqlx::MySqlConnection,
    dialect: &AtomicU8,
    runtime: &TidbPresetRuntime,
    policy: TiDbSessionPresetFailurePolicy,
    reason: String,
) -> Result<(), sea_orm::SqlxError> {
    use sea_orm::sqlx::Row;

    match policy {
        TiDbSessionPresetFailurePolicy::Reject => {
            runtime.record_reject_reason(&reason);
            tracing::warn!(
                reason = %reason,
                "TiDB session preset verification failed; rejecting connection"
            );
            Err(sea_orm::SqlxError::Protocol(format!(
                "tidb session preset rejected: {reason}"
            )))
        }
        TiDbSessionPresetFailurePolicy::Fallback => {
            runtime.mark_fallback();
            tracing::warn!(
                reason = %reason,
                "TiDB session preset verification failed; falling back to per-transaction settings"
            );
            if dialect.load(Ordering::Acquire) == MYSQL_DIALECT_UNKNOWN {
                let row = sea_orm::sqlx::raw_sql(MYSQL_DIALECT_PROBE_SQL)
                    .fetch_one(&mut *connection)
                    .await?;
                let version = row.try_get::<String, _>(0)?;
                let _ = dialect.compare_exchange(
                    MYSQL_DIALECT_UNKNOWN,
                    classify_mysql_dialect(&version),
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
            Ok(())
        }
    }
}
