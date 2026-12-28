use super::control::{CancelError, ControlConn, cancel_in_flight, close_control};
use super::drain::{DrainError, drain_and_verify};
use super::session::{RestoreError, SessionHandle, SessionRestore};
use super::terminate::terminate_with_control;
use super::timeout::RollbackConfirmation;
use crate::seaorm::connection::cause::ErrorCause;
use crate::seaorm::pool::quarantine;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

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

pub(super) async fn cleanup_transaction(
    db: DatabaseConnection,
    txn: DatabaseTransaction,
    session: SessionHandle,
    mut restore: SessionRestore,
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
                isolate_txn(&mut restore, backend, txn);
                return RollbackConfirmation::TimedOut {
                    session_terminated: false,
                };
            }
            Err(CancelError::Failed { reason, conn }) => {
                isolate_txn(&mut restore, backend, txn);
                let terminated = if conn.is_some() {
                    terminate_with_control(conn, &db, session, cleanup_timeout, Some(deadline))
                        .await
                } else {
                    false
                };
                return RollbackConfirmation::Isolated {
                    reason,
                    session_terminated: terminated,
                };
            }
        }
    }

    let ctx = TerminateCtx {
        db: &db,
        backend,
        session,
        cleanup_timeout,
        deadline,
    };

    if in_flight_query {
        match drain_and_verify(&txn, session, deadline).await {
            Ok(()) => {}
            Err(DrainError::TimedOut) => {
                return ctx.timed_out(control, &mut restore, txn).await;
            }
            Err(DrainError::Failed(reason)) => {
                return ctx.isolated(control, &mut restore, txn, reason).await;
            }
        }
    }

    // 无法证明取消在途语句后服务端无残余锁（如 TiDB）：先显式 ROLLBACK 释放已持前置锁，
    // 再隔离连接并终止服务端会话，回报 Isolated（`session_terminated` 记是否确认会话退出），不回报 Confirmed。
    if in_flight_query && !session.can_confirm_after_cancel() {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return ctx.timed_out(control, &mut restore, txn).await;
        }
        return match tokio::time::timeout(rem, txn.execute_unprepared("ROLLBACK")).await {
            Ok(Ok(_)) => {
                ctx.isolated(
                    control,
                    &mut restore,
                    txn,
                    "tidb in-flight query cancel cannot prove zero residual locks; session isolated and terminated"
                        .to_owned(),
                )
                .await
            }
            Ok(Err(error)) => {
                let reason = format!("rollback failed: {}", ErrorCause::of(&error).summary());
                ctx.isolated(control, &mut restore, txn, reason).await
            }
            Err(_) => ctx.timed_out(control, &mut restore, txn).await,
        };
    }

    match restore.restore_before(&txn, deadline).await {
        Ok(()) => {}
        Err(RestoreError::TimedOut) => return ctx.timed_out(control, &mut restore, txn).await,
        Err(RestoreError::Failed(reason)) => {
            return ctx.isolated(control, &mut restore, txn, reason).await;
        }
    }

    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return ctx.timed_out(control, &mut restore, txn).await;
    }

    match tokio::time::timeout(remaining, GuardedTxnOp::new(backend, txn.rollback(), true)).await {
        Ok(Ok(())) => {
            close_control(control).await;
            RollbackConfirmation::Confirmed
        }
        Ok(Err(error)) => {
            let reason = format!("rollback failed: {}", ErrorCause::of(&error).summary());
            let terminated =
                terminate_with_control(control, &db, session, cleanup_timeout, Some(deadline))
                    .await;
            RollbackConfirmation::Isolated {
                reason,
                session_terminated: terminated,
            }
        }
        Err(_) => {
            let terminated =
                terminate_with_control(control, &db, session, cleanup_timeout, Some(deadline))
                    .await;
            RollbackConfirmation::TimedOut {
                session_terminated: terminated,
            }
        }
    }
}

struct TerminateCtx<'a> {
    db: &'a DatabaseConnection,
    backend: DbBackend,
    session: SessionHandle,
    cleanup_timeout: Duration,
    deadline: Instant,
}

impl TerminateCtx<'_> {
    async fn timed_out(
        &self,
        control: Option<ControlConn>,
        restore: &mut SessionRestore,
        txn: DatabaseTransaction,
    ) -> RollbackConfirmation {
        isolate_txn(restore, self.backend, txn);
        let session_terminated = terminate_with_control(
            control,
            self.db,
            self.session,
            self.cleanup_timeout,
            Some(self.deadline),
        )
        .await;
        RollbackConfirmation::TimedOut { session_terminated }
    }

    async fn isolated(
        &self,
        control: Option<ControlConn>,
        restore: &mut SessionRestore,
        txn: DatabaseTransaction,
        reason: String,
    ) -> RollbackConfirmation {
        isolate_txn(restore, self.backend, txn);
        let session_terminated = terminate_with_control(
            control,
            self.db,
            self.session,
            self.cleanup_timeout,
            Some(self.deadline),
        )
        .await;
        RollbackConfirmation::Isolated {
            reason,
            session_terminated,
        }
    }
}

fn isolate_txn(restore: &mut SessionRestore, backend: DbBackend, txn: DatabaseTransaction) {
    restore.disarm();
    quarantine::mark_for_backend(backend);
    drop(txn);
}

/// 闭包把 `Arc<DatabaseTransaction>` 泄露到外部时，仍尝试终止服务端会话释放行锁，并登记隔离票据防止连接回池。
pub(super) async fn cleanup_leaked_handle(
    db: DatabaseConnection,
    backend: DbBackend,
    session: SessionHandle,
    mut restore: SessionRestore,
    cleanup_timeout: Duration,
) -> RollbackConfirmation {
    restore.disarm();
    quarantine::mark_for_backend(backend);
    let terminated = terminate_with_control(None, &db, session, cleanup_timeout, None).await;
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
    let terminated = terminate_with_control(None, &db, session, cleanup_timeout, None).await;
    RollbackConfirmation::Isolated {
        reason: "commit timed out; transaction outcome is indeterminate".to_owned(),
        session_terminated: terminated,
    }
}
