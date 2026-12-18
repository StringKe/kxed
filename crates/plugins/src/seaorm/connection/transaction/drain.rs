use super::session::SessionHandle;
use sea_orm::DatabaseTransaction;
use std::time::Instant;

#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
use crate::seaorm::connection::cause::ErrorCause;
#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
use sea_orm::{ConnectionTrait, DbErr};
#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
use std::time::Duration;

#[cfg(feature = "seaorm-mysql")]
use sea_orm::DbBackend;
#[cfg(feature = "seaorm-mysql")]
use std::sync::atomic::{AtomicI64, Ordering};

#[cfg(feature = "seaorm-mysql")]
static SYNC_SEQUENCE: AtomicI64 = AtomicI64::new(1);

pub(super) enum DrainError {
    #[cfg_attr(
        not(any(feature = "seaorm-mysql", feature = "seaorm-postgres")),
        allow(dead_code)
    )]
    TimedOut,
    #[cfg_attr(
        not(any(feature = "seaorm-mysql", feature = "seaorm-postgres")),
        allow(dead_code)
    )]
    Failed(String),
}

/// 排空被取消语句遗留在 TCP 流上的错误包，并在 MySQL/TiDB 上用单调序号验证协议未错位后再执行 `ROLLBACK`。
#[cfg_attr(
    not(any(feature = "seaorm-mysql", feature = "seaorm-postgres")),
    allow(unused_variables)
)]
pub(super) async fn drain_and_verify(
    txn: &DatabaseTransaction,
    session: SessionHandle,
    deadline: Instant,
) -> Result<(), DrainError> {
    match session {
        #[cfg(feature = "seaorm-mysql")]
        SessionHandle::MySql { .. } => {
            let rem = remaining_or_timeout(deadline)?;
            match tokio::time::timeout(rem, txn.execute_unprepared("DO 0")).await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) if is_server_database_error(&error) => {}
                Ok(Err(error)) => {
                    return Err(DrainError::Failed(format!(
                        "drain after cancel failed: {}",
                        ErrorCause::of(&error).summary()
                    )));
                }
                Err(_) => return Err(DrainError::TimedOut),
            }
            let seq = SYNC_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let stmt = sea_orm::Statement::from_sql_and_values(
                DbBackend::MySql,
                "SELECT CAST(? AS SIGNED) AS sync_seq",
                [seq.into()],
            );
            let rem = remaining_or_timeout(deadline)?;
            match tokio::time::timeout(rem, txn.query_one_raw(stmt)).await {
                Ok(Ok(Some(row))) if row.try_get::<i64>("", "sync_seq").ok() == Some(seq) => Ok(()),
                Ok(Ok(_)) => Err(DrainError::Failed(
                    "protocol stream desynchronized after query cancel".to_owned(),
                )),
                Ok(Err(error)) => Err(DrainError::Failed(format!(
                    "sync verification failed: {}",
                    ErrorCause::of(&error).summary()
                ))),
                Err(_) => Err(DrainError::TimedOut),
            }
        }
        #[cfg(feature = "seaorm-postgres")]
        SessionHandle::Postgres { .. } => {
            let rem = remaining_or_timeout(deadline)?;
            match tokio::time::timeout(rem, txn.execute_unprepared("SELECT 1")).await {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(error)) if is_server_database_error(&error) => Ok(()),
                Ok(Err(error)) => Err(DrainError::Failed(format!(
                    "drain after cancel failed: {}",
                    ErrorCause::of(&error).summary()
                ))),
                Err(_) => Err(DrainError::TimedOut),
            }
        }
        SessionHandle::Unsupported => Ok(()),
    }
}

#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
fn remaining_or_timeout(deadline: Instant) -> Result<Duration, DrainError> {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        Err(DrainError::TimedOut)
    } else {
        Ok(rem)
    }
}

#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
fn is_server_database_error(error: &DbErr) -> bool {
    matches!(
        error,
        DbErr::Exec(sea_orm::RuntimeErr::SqlxError(err))
            | DbErr::Query(sea_orm::RuntimeErr::SqlxError(err))
            if matches!(err.as_ref(), sea_orm::SqlxError::Database(_))
    )
}
