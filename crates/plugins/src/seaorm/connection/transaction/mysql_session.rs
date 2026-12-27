#![cfg(feature = "seaorm-mysql")]

use super::control::is_mysql_error;
use super::session::{SessionHandle, SessionRestore};
use crate::seaorm::connection::cause::ErrorCause;
use crate::seaorm::pool::dialect::{
    MYSQL_DIALECT_MYSQL, MYSQL_DIALECT_TIDB, MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING, lookup_mysql,
    record_mysql, should_combine_tidb_session_read,
};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr};
use std::time::Duration;

const MIN_INNODB_LOCK_WAIT_SECS: u64 = 1;
const MAX_INNODB_LOCK_WAIT_SECS: u64 = 3600;
const MYSQL_UNKNOWN_SYSTEM_VARIABLE: u16 = 1193;
const MYSQL_RESTRICTED_VARIABLE: u16 = 1227;
const MYSQL_SESSION_BASE_SQL: &str =
    "SELECT CAST(CONNECTION_ID() AS UNSIGNED) AS session_id, CAST(@@version AS CHAR) AS version";
const TIDB_SESSION_COMBINED_SQL: &str = "SELECT CAST(CONNECTION_ID() AS UNSIGNED) AS session_id, CAST(@@version AS CHAR) AS version, CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED) AS fair_locking";
const TIDB_FAIR_LOCKING_SQL: &str =
    "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED) AS fair_locking";

enum FairLockingRead {
    Combined,
    Unavailable,
    Deferred,
}

pub(super) fn mysql_lock_wait_secs(timeout: Duration) -> u64 {
    let rounded = timeout
        .as_secs()
        .saturating_add(u64::from(timeout.subsec_nanos() > 0));
    rounded.clamp(MIN_INNODB_LOCK_WAIT_SECS, MAX_INNODB_LOCK_WAIT_SECS)
}

/// 公平锁变量不存在（`1193`）或账号没有 `RESTRICTED_VARIABLES_ADMIN`（`1227`，如 TiDB Cloud）时按不可用处理。
fn fair_locking_unavailable(error: &DbErr) -> bool {
    let (DbErr::Query(sea_orm::RuntimeErr::SqlxError(sqlx))
    | DbErr::Exec(sea_orm::RuntimeErr::SqlxError(sqlx))) = error
    else {
        return false;
    };
    is_mysql_error(sqlx.as_ref(), MYSQL_UNKNOWN_SYSTEM_VARIABLE)
        || is_mysql_error(sqlx.as_ref(), MYSQL_RESTRICTED_VARIABLE)
}

/// 已识别为 TiDB 的连接池在单次查询中合并读取 `CONNECTION_ID()`、`@@version` 与本会话 `fair_locking`；
/// 仍按本次实际返回的 `@@version` 判定取消语义，遇 `1193` 未知变量或 `1227` 受限变量时自动回退基础查询并降级缓存。
pub(super) async fn prepare_mysql_session(
    db: &DatabaseConnection,
    txn: &DatabaseTransaction,
    restore: &mut SessionRestore,
) -> Result<SessionHandle, DbErr> {
    let cached = lookup_mysql(db);
    let try_combined = should_combine_tidb_session_read(cached);
    let query = |sql: &'static str| sea_orm::Statement::from_string(DbBackend::MySql, sql);
    let (row, fair_locking_read) = if try_combined {
        match txn.query_one_raw(query(TIDB_SESSION_COMBINED_SQL)).await {
            Ok(row) => (row, FairLockingRead::Combined),
            Err(ref error) if fair_locking_unavailable(error) => {
                let row = txn.query_one_raw(query(MYSQL_SESSION_BASE_SQL)).await?;
                (row, FairLockingRead::Unavailable)
            }
            Err(error) => return Err(error),
        }
    } else {
        let row = txn.query_one_raw(query(MYSQL_SESSION_BASE_SQL)).await?;
        let mode = if cached == MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING {
            FairLockingRead::Unavailable
        } else {
            FairLockingRead::Deferred
        };
        (row, mode)
    };
    let row = row.ok_or_else(|| DbErr::Custom("missing CONNECTION_ID() row".to_owned()))?;
    let session_id = row
        .try_get::<u64>("", "session_id")
        .or_else(|_| row.try_get::<i64>("", "session_id").map(|id| id as u64))?;
    let version: String = row.try_get("", "version")?;
    let is_tidb = matches!(
        kxed_core::audit::SqlDialect::from_mysql_version(&version),
        kxed_core::audit::SqlDialect::TiDb
    );
    if !is_tidb {
        if cached != MYSQL_DIALECT_MYSQL {
            record_mysql(db, MYSQL_DIALECT_MYSQL);
        }
    } else {
        match fair_locking_read {
            FairLockingRead::Combined => {
                let current = row.try_get::<i64>("", "fair_locking").ok();
                disable_tidb_fair_locking_if_enabled(txn, restore, current).await;
            }
            FairLockingRead::Unavailable => {
                if cached != MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING {
                    record_mysql(db, MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING);
                }
            }
            FairLockingRead::Deferred => {
                let var_supported = disable_tidb_fair_locking_best_effort(txn, restore).await;
                let next_state = if var_supported {
                    MYSQL_DIALECT_TIDB
                } else {
                    MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING
                };
                if cached != next_state {
                    record_mysql(db, next_state);
                }
            }
        }
    }
    Ok(SessionHandle::MySql {
        session_id,
        is_tidb,
    })
}

/// 仅对本会话关闭 TiDB fair locking，避免 `KILL TIDB QUERY` 后 TiKV `WakeUpModeForceLock` 在阻塞解除时仍给被阻塞键加孤儿锁。
/// 即使关闭成功，跨 Region 多键悲观写仍可能因 `asyncPessimisticRollback` 上下文取消留残锁，故 TiDB 在途取消仍一律隔离不报 `Confirmed`。
async fn disable_tidb_fair_locking_best_effort(
    txn: &DatabaseTransaction,
    restore: &mut SessionRestore,
) -> bool {
    let stmt = sea_orm::Statement::from_string(DbBackend::MySql, TIDB_FAIR_LOCKING_SQL);
    let current = match txn.query_one_raw(stmt).await {
        Ok(Some(row)) => row.try_get::<i64>("", "fair_locking").ok(),
        Ok(None) => None,
        Err(ref error) if fair_locking_unavailable(error) => return false,
        Err(_) => None,
    };
    disable_tidb_fair_locking_if_enabled(txn, restore, current).await;
    true
}

async fn disable_tidb_fair_locking_if_enabled(
    txn: &DatabaseTransaction,
    restore: &mut SessionRestore,
    current: Option<i64>,
) {
    if matches!(current, Some(v) if v != 0) {
        match txn
            .execute_unprepared("SET SESSION tidb_pessimistic_txn_fair_locking = OFF")
            .await
        {
            Ok(_) => restore.record_tidb_fair_locking(true),
            Err(error) => {
                tracing::debug!(
                    reason = %ErrorCause::of(&error).summary(),
                    "could not disable session tidb_pessimistic_txn_fair_locking"
                );
            }
        }
    }
}
