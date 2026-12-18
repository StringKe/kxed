use crate::seaorm::connection::cause::ErrorCause;
use crate::seaorm::pool::quarantine;
use kxed_core::AppErr;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, DbErr};
use std::time::{Duration, Instant};

#[cfg(feature = "seaorm-mysql")]
const MIN_INNODB_LOCK_WAIT_SECS: u64 = 1;
#[cfg(feature = "seaorm-mysql")]
const MAX_INNODB_LOCK_WAIT_SECS: u64 = 3600;

#[derive(Clone, Copy, Debug)]
pub(super) enum SessionHandle {
    #[cfg(feature = "seaorm-mysql")]
    MySql {
        session_id: u64,
        is_tidb: bool,
        safe_for_cancel_confirm: bool,
    },
    #[cfg(feature = "seaorm-postgres")]
    Postgres {
        pid: i32,
    },
    Unsupported,
}

impl SessionHandle {
    pub(super) const fn supports_cancel(self) -> bool {
        !matches!(self, Self::Unsupported)
    }

    /// 取消在途语句并确认 `ROLLBACK` 后，是否可确定服务端不会再在阻塞解除时替本事务加锁。
    pub(super) const fn can_confirm_after_cancel(self) -> bool {
        match self {
            #[cfg(feature = "seaorm-mysql")]
            Self::MySql {
                is_tidb,
                safe_for_cancel_confirm,
                ..
            } => !is_tidb || safe_for_cancel_confirm,
            #[cfg(feature = "seaorm-postgres")]
            Self::Postgres { .. } => true,
            Self::Unsupported => true,
        }
    }

    #[cfg(all(test, feature = "seaorm-mysql"))]
    pub(super) fn mark_fair_locking_unconfirmed(&mut self) {
        if let Self::MySql {
            safe_for_cancel_confirm,
            ..
        } = self
        {
            *safe_for_cancel_confirm = false;
        }
    }
}

/// 追踪本事务改过的连接级会话变量；若退出前未成功恢复原值，在 drop 时先于 `txn` 登记连接隔离票据。
pub(super) struct SessionRestore {
    backend: DbBackend,
    #[cfg(feature = "seaorm-mysql")]
    tidb_fair_locking_original: Option<bool>,
    #[cfg(feature = "seaorm-mysql")]
    innodb_lock_wait_original: Option<u64>,
    dirty: bool,
}

impl SessionRestore {
    pub(super) const fn clean(backend: DbBackend) -> Self {
        Self {
            backend,
            #[cfg(feature = "seaorm-mysql")]
            tidb_fair_locking_original: None,
            #[cfg(feature = "seaorm-mysql")]
            innodb_lock_wait_original: None,
            dirty: false,
        }
    }

    pub(super) const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 标记已由调用方接管隔离，不再在 drop 时重复登记票据。
    pub(super) fn disarm(&mut self) {
        self.dirty = false;
    }

    #[cfg(feature = "seaorm-mysql")]
    fn record_tidb_fair_locking(&mut self, original: bool) {
        if self.tidb_fair_locking_original.is_none() {
            self.tidb_fair_locking_original = Some(original);
        }
        self.dirty = true;
    }

    #[cfg(feature = "seaorm-mysql")]
    fn record_innodb_lock_wait(&mut self, original: u64) {
        if self.innodb_lock_wait_original.is_none() {
            self.innodb_lock_wait_original = Some(original);
        }
        self.dirty = true;
    }

    #[cfg(feature = "seaorm-mysql")]
    fn restore_sql(&self) -> Option<String> {
        let mut clauses = Vec::new();
        if let Some(original) = self.tidb_fair_locking_original {
            let val = if original { "ON" } else { "OFF" };
            clauses.push(format!("SESSION tidb_pessimistic_txn_fair_locking = {val}"));
        }
        if let Some(secs) = self.innodb_lock_wait_original {
            clauses.push(format!("SESSION innodb_lock_wait_timeout = {secs}"));
        }
        if clauses.is_empty() {
            None
        } else {
            Some(format!("SET {}", clauses.join(", ")))
        }
    }

    /// 在事务提交或正常回滚前恢复本事务改过的会话变量；失败则保持 `dirty` 以便丢弃时隔离连接。
    pub(super) async fn restore_now(&mut self, txn: &DatabaseTransaction) -> Result<(), DbErr> {
        if !self.dirty {
            return Ok(());
        }
        #[cfg(feature = "seaorm-mysql")]
        if let Some(sql) = self.restore_sql() {
            txn.execute_unprepared(&sql).await?;
        }
        #[cfg(not(feature = "seaorm-mysql"))]
        let _ = txn;
        self.dirty = false;
        Ok(())
    }

    /// 在清理期限内恢复会话变量；超时或失败时保持 `dirty`，由调用方隔离连接不回池。
    pub(super) async fn restore_before(
        &mut self,
        txn: &DatabaseTransaction,
        deadline: Instant,
    ) -> Result<(), RestoreError> {
        if !self.dirty {
            return Ok(());
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(RestoreError::TimedOut);
        }
        match tokio::time::timeout(rem, self.restore_now(txn)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(RestoreError::Failed(format!(
                "restore session variables failed: {}",
                ErrorCause::of(&error).summary()
            ))),
            Err(_) => Err(RestoreError::TimedOut),
        }
    }
}

impl Drop for SessionRestore {
    fn drop(&mut self) {
        if self.dirty {
            quarantine::mark_for_backend(self.backend);
        }
    }
}

pub(super) enum RestoreError {
    TimedOut,
    Failed(String),
}

/// 采集服务端会话标识；在 TiDB 上尽力临时关闭本会话 `tidb_pessimistic_txn_fair_locking`，避免取消等待后 TiKV 仍强行加锁。
pub(super) async fn prepare_session(
    txn: &DatabaseTransaction,
    restore: &mut SessionRestore,
    lock_wait_timeout: Option<Duration>,
) -> Result<SessionHandle, AppErr> {
    let session = match txn.get_database_backend() {
        #[cfg(feature = "seaorm-mysql")]
        DbBackend::MySql => prepare_mysql_session(txn, restore).await?,
        #[cfg(feature = "seaorm-postgres")]
        DbBackend::Postgres => prepare_postgres_session(txn).await?,
        _ => SessionHandle::Unsupported,
    };
    if let Some(timeout) = lock_wait_timeout {
        apply_lock_wait_timeout(txn, restore, timeout).await?;
    }
    Ok(session)
}

/// 在当前事务连接上设置事务局部锁等待上限，并在 `restore` 中记录原值以便结束前自动还原。
pub(super) async fn apply_lock_wait_timeout(
    txn: &DatabaseTransaction,
    restore: &mut SessionRestore,
    timeout: Duration,
) -> Result<(), AppErr> {
    if timeout.is_zero() {
        return Err(AppErr::bad_request(
            "lock_wait_timeout must be greater than zero",
        ));
    }
    match txn.get_database_backend() {
        #[cfg(feature = "seaorm-mysql")]
        DbBackend::MySql => {
            let target_secs = mysql_lock_wait_secs(timeout);
            let stmt = sea_orm::Statement::from_string(
                DbBackend::MySql,
                "SELECT CAST(@@SESSION.innodb_lock_wait_timeout AS UNSIGNED) AS wait_secs",
            );
            let row = txn
                .query_one_raw(stmt)
                .await?
                .ok_or_else(|| DbErr::Custom("missing innodb_lock_wait_timeout row".to_owned()))?;
            let original = row
                .try_get::<u64>("", "wait_secs")
                .or_else(|_| row.try_get::<i64>("", "wait_secs").map(|v| v as u64))?;
            if original != target_secs {
                let sql = format!("SET SESSION innodb_lock_wait_timeout = {target_secs}");
                txn.execute_unprepared(&sql).await?;
                restore.record_innodb_lock_wait(original);
            }
            Ok(())
        }
        #[cfg(feature = "seaorm-postgres")]
        DbBackend::Postgres => {
            let _ = restore;
            let ms = timeout.as_millis().clamp(1, i32::MAX as u128);
            let sql = format!("SET LOCAL lock_timeout = '{ms}ms'");
            txn.execute_unprepared(&sql).await?;
            Ok(())
        }
        _ => {
            let _ = restore;
            Err(DbErr::BackendNotSupported {
                db: "SQLite",
                ctx: "transaction-local lock_wait_timeout",
            }
            .into())
        }
    }
}

#[cfg(feature = "seaorm-mysql")]
fn mysql_lock_wait_secs(timeout: Duration) -> u64 {
    let rounded = timeout
        .as_secs()
        .saturating_add(u64::from(timeout.subsec_nanos() > 0));
    rounded.clamp(MIN_INNODB_LOCK_WAIT_SECS, MAX_INNODB_LOCK_WAIT_SECS)
}

#[cfg(feature = "seaorm-mysql")]
async fn prepare_mysql_session(
    txn: &DatabaseTransaction,
    restore: &mut SessionRestore,
) -> Result<SessionHandle, DbErr> {
    let stmt = sea_orm::Statement::from_string(
        DbBackend::MySql,
        "SELECT CAST(CONNECTION_ID() AS UNSIGNED) AS session_id, CAST(@@version AS CHAR) AS version",
    );
    let row = txn
        .query_one_raw(stmt)
        .await?
        .ok_or_else(|| DbErr::Custom("missing CONNECTION_ID() row".to_owned()))?;
    let session_id = row
        .try_get::<u64>("", "session_id")
        .or_else(|_| row.try_get::<i64>("", "session_id").map(|id| id as u64))?;
    let version: String = row.try_get("", "version")?;
    let is_tidb = matches!(
        kxed_core::audit::SqlDialect::from_mysql_version(&version),
        kxed_core::audit::SqlDialect::TiDb
    );
    let safe_for_cancel_confirm = if is_tidb {
        disable_tidb_fair_locking_best_effort(txn, restore).await
    } else {
        true
    };
    Ok(SessionHandle::MySql {
        session_id,
        is_tidb,
        safe_for_cancel_confirm,
    })
}

/// 仅对本会话关闭 TiDB fair locking，避免 `KILL TIDB QUERY` 后 TiKV `WakeUpModeForceLock` 在阻塞解除时仍强行加孤儿锁。
/// 若托管库拒绝设置该变量，不阻断正常事务，但返回 `false` 禁止在途取消后回报 `Confirmed`。
#[cfg(feature = "seaorm-mysql")]
async fn disable_tidb_fair_locking_best_effort(
    txn: &DatabaseTransaction,
    restore: &mut SessionRestore,
) -> bool {
    let stmt = sea_orm::Statement::from_string(
        DbBackend::MySql,
        "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED) AS fair_locking",
    );
    let current = match txn.query_one_raw(stmt).await {
        Ok(Some(row)) => row.try_get::<i64>("", "fair_locking").ok(),
        Ok(None) | Err(_) => None,
    };
    match current {
        Some(0) => true,
        Some(_) => {
            match txn
                .execute_unprepared("SET SESSION tidb_pessimistic_txn_fair_locking = OFF")
                .await
            {
                Ok(_) => {
                    restore.record_tidb_fair_locking(true);
                    true
                }
                Err(error) => {
                    tracing::debug!(
                        reason = %ErrorCause::of(&error).summary(),
                        "could not disable session tidb_pessimistic_txn_fair_locking; in-flight cancel will isolate instead of confirming"
                    );
                    false
                }
            }
        }
        None => false,
    }
}

#[cfg(feature = "seaorm-postgres")]
async fn prepare_postgres_session(txn: &DatabaseTransaction) -> Result<SessionHandle, DbErr> {
    let stmt =
        sea_orm::Statement::from_string(DbBackend::Postgres, "SELECT pg_backend_pid() AS pid");
    let row = txn
        .query_one_raw(stmt)
        .await?
        .ok_or_else(|| DbErr::Custom("missing pg_backend_pid() row".to_owned()))?;
    let pid: i32 = row.try_get("", "pid")?;
    Ok(SessionHandle::Postgres { pid })
}
