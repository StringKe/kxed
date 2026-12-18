use super::control::{
    cancel_in_flight, close_control, terminate_with_control, CancelError, ControlConn,
};
use super::timeout::RollbackConfirmation;
use crate::seaorm::connection::cause::ErrorCause;
use crate::seaorm::pool::quarantine;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

#[cfg(feature = "seaorm-mysql")]
use std::sync::atomic::{AtomicI64, Ordering};

#[cfg(feature = "seaorm-mysql")]
static SYNC_SEQUENCE: AtomicI64 = AtomicI64::new(1);

#[derive(Clone, Copy, Debug)]
pub(super) enum SessionHandle {
    #[cfg(feature = "seaorm-mysql")]
    MySql {
        session_id: u64,
        is_tidb: bool,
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
}

/// 字段按声明顺序 drop：超时取消 `future` 时先登记隔离票据，再 drop 内部 `DatabaseTransaction`，确保 `after_release` 必见票据。
pub(super) struct GuardedTxnOp<T> {
    guard: QuarantineOnDrop,
    quarantine_on_err: bool,
    future: Pin<Box<dyn Future<Output = Result<T, DbErr>> + Send>>,
}

impl<T> GuardedTxnOp<T> {
    pub(super) fn new<F>(backend: DbBackend, future: F, quarantine_on_err: bool) -> Self
    where
        F: Future<Output = Result<T, DbErr>> + Send + 'static,
    {
        Self {
            guard: QuarantineOnDrop {
                backend,
                armed: true,
            },
            quarantine_on_err,
            future: Box::pin(future),
        }
    }
}

impl<T> Future for GuardedTxnOp<T> {
    type Output = Result<T, DbErr>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let outcome = self.future.as_mut().poll(cx);
        match &outcome {
            Poll::Ready(Ok(_)) => self.guard.armed = false,
            Poll::Ready(Err(_)) if !self.quarantine_on_err => self.guard.armed = false,
            _ => {}
        }
        outcome
    }
}

struct QuarantineOnDrop {
    backend: DbBackend,
    armed: bool,
}

impl Drop for QuarantineOnDrop {
    fn drop(&mut self) {
        if self.armed {
            quarantine::mark_for_backend(self.backend);
        }
    }
}

/// 在事务刚开启、尚未持有行锁时采集服务端会话标识，供超时后通过独立控制连接取消在途语句。
pub(super) async fn capture_session(txn: &DatabaseTransaction) -> Result<SessionHandle, DbErr> {
    match txn.get_database_backend() {
        #[cfg(feature = "seaorm-mysql")]
        DbBackend::MySql => {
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
            Ok(SessionHandle::MySql {
                session_id,
                is_tidb,
            })
        }
        #[cfg(feature = "seaorm-postgres")]
        DbBackend::Postgres => {
            let stmt = sea_orm::Statement::from_string(
                DbBackend::Postgres,
                "SELECT pg_backend_pid() AS pid",
            );
            let row = txn
                .query_one_raw(stmt)
                .await?
                .ok_or_else(|| DbErr::Custom("missing pg_backend_pid() row".to_owned()))?;
            let pid: i32 = row.try_get("", "pid")?;
            Ok(SessionHandle::Postgres { pid })
        }
        _ => Ok(SessionHandle::Unsupported),
    }
}

pub(super) async fn cleanup_transaction(
    db: DatabaseConnection,
    txn: DatabaseTransaction,
    session: SessionHandle,
    cleanup_timeout: Duration,
    in_flight_query: bool,
) -> RollbackConfirmation {
    let backend = txn.get_database_backend();
    let deadline = Instant::now() + cleanup_timeout;
    let mut control: Option<ControlConn> = None;

    if in_flight_query && session.supports_cancel() {
        match cancel_in_flight(&db, session, deadline).await {
            Ok(conn) => control = Some(conn),
            Err(CancelError::TimedOut) => {
                quarantine::mark_for_backend(backend);
                drop(txn);
                return RollbackConfirmation::TimedOut {
                    session_terminated: false,
                };
            }
            Err(CancelError::Failed { reason, conn }) => {
                quarantine::mark_for_backend(backend);
                drop(txn);
                close_control(conn).await;
                return RollbackConfirmation::Isolated {
                    reason,
                    session_terminated: false,
                };
            }
        }
    }

    if in_flight_query {
        match drain_and_verify(&txn, session, deadline).await {
            Ok(()) => {}
            Err(DrainError::TimedOut) => {
                quarantine::mark_for_backend(backend);
                drop(txn);
                let terminated =
                    terminate_with_control(control, &db, session, cleanup_timeout).await;
                return RollbackConfirmation::TimedOut {
                    session_terminated: terminated,
                };
            }
            Err(DrainError::Failed(reason)) => {
                quarantine::mark_for_backend(backend);
                drop(txn);
                let terminated =
                    terminate_with_control(control, &db, session, cleanup_timeout).await;
                return RollbackConfirmation::Isolated {
                    reason,
                    session_terminated: terminated,
                };
            }
        }
    }

    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        quarantine::mark_for_backend(backend);
        drop(txn);
        let terminated = terminate_with_control(control, &db, session, cleanup_timeout).await;
        return RollbackConfirmation::TimedOut {
            session_terminated: terminated,
        };
    }

    match tokio::time::timeout(remaining, GuardedTxnOp::new(backend, txn.rollback(), true)).await {
        Ok(Ok(())) => {
            close_control(control).await;
            RollbackConfirmation::Confirmed
        }
        Ok(Err(error)) => {
            let reason = format!("rollback failed: {}", ErrorCause::of(&error).summary());
            let terminated = terminate_with_control(control, &db, session, cleanup_timeout).await;
            RollbackConfirmation::Isolated {
                reason,
                session_terminated: terminated,
            }
        }
        Err(_) => {
            let terminated = terminate_with_control(control, &db, session, cleanup_timeout).await;
            RollbackConfirmation::TimedOut {
                session_terminated: terminated,
            }
        }
    }
}

/// 闭包把 `Arc<DatabaseTransaction>` 泄露到外部时，仍尝试终止服务端会话释放行锁，并登记隔离票据防止连接回池。
pub(super) async fn cleanup_leaked_handle(
    db: DatabaseConnection,
    backend: DbBackend,
    session: SessionHandle,
    cleanup_timeout: Duration,
) -> RollbackConfirmation {
    quarantine::mark_for_backend(backend);
    let terminated = terminate_with_control(None, &db, session, cleanup_timeout).await;
    RollbackConfirmation::Isolated {
        reason: "transaction handle outlived the closure".to_owned(),
        session_terminated: terminated,
    }
}

/// `COMMIT` 已发往网络后超时无法确认提交与否；`GuardedTxnOp` 已隔离连接，这里只做尽力终止并回报隔离结果。
pub(super) async fn cleanup_uncertain_commit(
    db: DatabaseConnection,
    session: SessionHandle,
    cleanup_timeout: Duration,
) -> RollbackConfirmation {
    let terminated = terminate_with_control(None, &db, session, cleanup_timeout).await;
    RollbackConfirmation::Isolated {
        reason: "commit timed out; transaction outcome is indeterminate".to_owned(),
        session_terminated: terminated,
    }
}

enum DrainError {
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
async fn drain_and_verify(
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
