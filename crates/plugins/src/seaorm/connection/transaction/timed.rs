use super::begin_with_isolation;
use super::cancel::{
    GuardedTxnOp, cleanup_leaked_handle, cleanup_transaction, cleanup_uncertain_commit,
};
use super::failure::{self, Step};
use super::session::{RestoreError, SessionHandle, SessionRestore, prepare_session};
use super::timeout::{
    RollbackConfirmation, RollbackHandle, TimedTransactionError, TimeoutPhase,
    TransactionTimeoutOptions,
};
use kxed_core::AppErr;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction};
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

/// 在单次事务内执行 `work` 并受 `options.budget()` 约束；超时时立即返回并后台执行语句取消（MySQL/TiDB `KILL QUERY`、PostgreSQL `pg_cancel_backend`）与回滚确认，失败则隔离连接不回池。
pub async fn transaction_for<T, F, Fut>(
    db: &DatabaseConnection,
    options: impl Into<TransactionTimeoutOptions>,
    work: F,
) -> Result<T, TimedTransactionError>
where
    F: FnOnce(Arc<DatabaseTransaction>) -> Fut,
    Fut: Future<Output = Result<T, AppErr>>,
{
    let options = options.into();
    let deadline = Instant::now() + options.budget();

    let txn = match run_before(
        deadline,
        begin_with_isolation(db, options.isolation_level()),
    )
    .await
    {
        Ok(Ok(txn)) => txn,
        Ok(Err(error)) => {
            return Err(TimedTransactionError::Failed {
                error,
                rollback: None,
            });
        }
        Err(()) => {
            return Err(TimedTransactionError::TimedOut {
                phase: TimeoutPhase::Begin,
                rollback: RollbackHandle::ready(RollbackConfirmation::TimedOut {
                    session_terminated: false,
                }),
            });
        }
    };

    let backend = txn.get_database_backend();
    let mut restore = SessionRestore::clean(backend);
    let session = match run_before(
        deadline,
        prepare_session(db, &txn, &mut restore, options.lock_wait_timeout()),
    )
    .await
    {
        Ok(Ok(session)) => session,
        Ok(Err(error)) => {
            let rollback = RollbackHandle::spawn(cleanup_transaction(
                db.clone(),
                txn,
                SessionHandle::Unsupported,
                restore,
                options.cleanup(),
                false,
            ));
            return Err(TimedTransactionError::Failed {
                error,
                rollback: Some(rollback),
            });
        }
        Err(()) => {
            let rollback = RollbackHandle::spawn(cleanup_transaction(
                db.clone(),
                txn,
                SessionHandle::Unsupported,
                restore,
                options.cleanup(),
                true,
            ));
            return Err(TimedTransactionError::TimedOut {
                phase: TimeoutPhase::Begin,
                rollback,
            });
        }
    };

    let txn = Arc::new(txn);
    let outcome = run_before(deadline, Box::pin(work(txn.clone()))).await;

    let txn = match Arc::try_unwrap(txn) {
        Ok(txn) => txn,
        Err(_leaked) => {
            let rollback = RollbackHandle::spawn(cleanup_leaked_handle(
                db.clone(),
                backend,
                session,
                restore,
                options.cleanup(),
            ));
            return match outcome {
                Err(()) => Err(TimedTransactionError::TimedOut {
                    phase: TimeoutPhase::Body,
                    rollback,
                }),
                Ok(_) => Err(TimedTransactionError::Failed {
                    error: AppErr::invariant(
                        "the transaction handle outlived the transaction closure",
                    ),
                    rollback: Some(rollback),
                }),
            };
        }
    };

    match outcome {
        Ok(Ok(value)) => {
            if let Err(err) = restore.restore_before(&txn, deadline).await {
                let rollback = RollbackHandle::spawn(cleanup_transaction(
                    db.clone(),
                    txn,
                    session,
                    restore,
                    options.cleanup(),
                    matches!(err, RestoreError::TimedOut),
                ));
                return match err {
                    RestoreError::TimedOut => Err(TimedTransactionError::TimedOut {
                        phase: TimeoutPhase::Body,
                        rollback,
                    }),
                    RestoreError::Failed(reason) => Err(TimedTransactionError::Failed {
                        error: AppErr::internal(reason),
                        rollback: Some(rollback),
                    }),
                };
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let rollback = RollbackHandle::spawn(cleanup_transaction(
                    db.clone(),
                    txn,
                    session,
                    restore,
                    options.cleanup(),
                    false,
                ));
                return Err(TimedTransactionError::TimedOut {
                    phase: TimeoutPhase::Body,
                    rollback,
                });
            }
            match tokio::time::timeout(remaining, GuardedTxnOp::new(backend, txn.commit(), false))
                .await
            {
                Ok(Ok(())) => Ok(value),
                Ok(Err(error)) => {
                    failure::report(Step::Commit, &error, false);
                    Err(TimedTransactionError::Failed {
                        error: error.into(),
                        rollback: None,
                    })
                }
                Err(_) => {
                    let rollback = RollbackHandle::spawn(cleanup_uncertain_commit(
                        db.clone(),
                        session,
                        options.cleanup(),
                    ));
                    Err(TimedTransactionError::TimedOut {
                        phase: TimeoutPhase::Commit,
                        rollback,
                    })
                }
            }
        }
        Ok(Err(error)) => {
            let rollback = RollbackHandle::spawn(cleanup_transaction(
                db.clone(),
                txn,
                session,
                restore,
                options.cleanup(),
                false,
            ));
            Err(TimedTransactionError::Failed {
                error,
                rollback: Some(rollback),
            })
        }
        Err(()) => {
            let rollback = RollbackHandle::spawn(cleanup_transaction(
                db.clone(),
                txn,
                session,
                restore,
                options.cleanup(),
                true,
            ));
            Err(TimedTransactionError::TimedOut {
                phase: TimeoutPhase::Body,
                rollback,
            })
        }
    }
}

async fn run_before<F>(deadline: Instant, future: F) -> Result<F::Output, ()>
where
    F: Future,
{
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(());
    }
    tokio::time::timeout(remaining, future)
        .await
        .map_err(|_| ())
}
