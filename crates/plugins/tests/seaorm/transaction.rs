//! `transaction(db, attempts, work)`：`database_busy` 回滚后整段重放，非冲突错误回滚后直接返回，次数耗尽时返回末次错误。
#![cfg(feature = "seaorm-sqlite")]

use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, CallFailure, FailureClass, StatusCode};
use kxed_plugins::seaorm::sea_orm::{
    ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement, TransactionTrait,
};
use kxed_plugins::seaorm::{
    dialect, transaction, transaction_for, AppCtxDatabase, CancellableTransaction,
    RollbackConfirmation, TimedTransactionError, TimeoutPhase, TransactionTimeoutOptions,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

async fn database() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared("CREATE TABLE notes (body TEXT NOT NULL)")
        .await
        .unwrap();
    db
}

async fn rows(db: &DatabaseConnection) -> i64 {
    let sql = Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) AS n FROM notes");
    let row = db.query_one_raw(sql).await.unwrap().unwrap();
    row.try_get("", "n").unwrap()
}

fn busy() -> AppErr {
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "database is busy").with_code("database_busy")
}

/// 每次执行先写一行；前两次以 `database_busy` 失败，它们的写入随回滚消失，只留下第三次的一行。
#[tokio::test]
async fn a_conflicted_transaction_is_replayed_from_the_start() {
    let db = database().await;
    let runs = AtomicU32::new(0);
    let written = transaction(&db, 3, |txn| {
        let run = runs.fetch_add(1, Ordering::SeqCst) + 1;
        async move {
            txn.execute_unprepared("INSERT INTO notes (body) VALUES ('kept')")
                .await?;
            if run < 3 {
                return Err(busy());
            }
            Ok(run)
        }
    })
    .await
    .unwrap();
    assert_eq!(written, 3);
    assert_eq!(rows(&db).await, 1);
}

#[tokio::test]
async fn other_errors_roll_back_without_a_replay() {
    let db = database().await;
    let runs = AtomicU32::new(0);
    let refused: Result<(), AppErr> = transaction(&db, 3, |txn| {
        runs.fetch_add(1, Ordering::SeqCst);
        async move {
            txn.execute_unprepared("INSERT INTO notes (body) VALUES ('lost')")
                .await?;
            Err(AppErr::conflict("the order is already paid"))
        }
    })
    .await;
    assert_eq!(refused.unwrap_err().status(), StatusCode::CONFLICT);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(rows(&db).await, 0);
}

#[tokio::test]
async fn the_last_conflict_is_returned_when_attempts_run_out() {
    let db = database().await;
    let runs = AtomicU32::new(0);
    let exhausted: Result<(), AppErr> = transaction(&db, 2, |_txn| {
        runs.fetch_add(1, Ordering::SeqCst);
        async { Err(busy()) }
    })
    .await;
    assert_eq!(exhausted.unwrap_err().code(), Some("database_busy"));
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

/// 闭包留住事务句柄是调用写法错误，重试同一段代码仍然留住它，所以是 `Settled`；闭包已经执行完，留住的句柄之后还能提交，所以 `may_have_executed()` 为真。
#[tokio::test]
async fn a_leaked_transaction_handle_is_a_settled_error_that_may_have_executed() {
    let db = database().await;
    let kept = std::sync::Mutex::new(None);
    let leaked: Result<(), AppErr> = transaction(&db, 3, |txn| {
        *kept.lock().unwrap() = Some(txn);
        async { Ok(()) }
    })
    .await;
    drop(kept);
    let error = leaked.unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(error.may_have_executed());
}

/// 截止时刻已到的上下文中，发生冲突后跳过退避重放，直接返回当次 `database_busy`。
#[tokio::test]
async fn ctx_transaction_stops_replaying_at_the_deadline() {
    let db = database().await;
    let ctx = AppCtx::new(AppState::with_framework_state(db).unwrap())
        .with_deadline(std::time::Instant::now());
    let runs = AtomicU32::new(0);
    let late: Result<(), AppErr> = ctx
        .transaction(5, |_txn| {
            runs.fetch_add(1, Ordering::SeqCst);
            async { Err(busy()) }
        })
        .await;
    assert_eq!(late.unwrap_err().code(), Some("database_busy"));
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn transaction_for_commits_and_confirms_rollback_on_error_and_timeout() {
    let db = database().await;
    let ok = transaction_for(&db, Duration::from_secs(2), |txn| async move {
        txn.execute_unprepared("INSERT INTO notes (body) VALUES ('ok')")
            .await?;
        Ok(42_u32)
    })
    .await
    .unwrap();
    assert_eq!(ok, 42);
    assert_eq!(rows(&db).await, 1);

    let err = transaction_for(&db, Duration::from_secs(2), |txn| async move {
        txn.execute_unprepared("INSERT INTO notes (body) VALUES ('rolled-back')")
            .await?;
        Err::<(), AppErr>(AppErr::conflict("business conflict"))
    })
    .await
    .unwrap_err();
    assert!(!err.is_timed_out());
    assert_eq!(
        err.wait_rollback().await,
        Some(RollbackConfirmation::Confirmed)
    );
    assert_eq!(rows(&db).await, 1);

    let timed = transaction_for(
        &db,
        TransactionTimeoutOptions::new(Duration::from_millis(20)),
        |txn| async move {
            txn.execute_unprepared("INSERT INTO notes (body) VALUES ('timed-out')")
                .await?;
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok::<(), AppErr>(())
        },
    )
    .await
    .unwrap_err();
    let (phase, rollback) = match timed {
        TimedTransactionError::TimedOut { phase, rollback } => (phase, rollback),
        other => panic!("expected TimedOut, got {other:?}"),
    };
    assert_eq!(phase, TimeoutPhase::Body);
    assert_eq!(rollback.await, RollbackConfirmation::Confirmed);
    assert_eq!(rows(&db).await, 1);

    let ctx = AppCtx::new(AppState::with_framework_state(db.clone()).unwrap());
    let timed_err: AppErr = ctx
        .transaction_for(Duration::from_millis(10), |_txn| async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok::<(), AppErr>(())
        })
        .await
        .unwrap_err()
        .into();
    assert_eq!(timed_err.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(timed_err.code(), Some("database_transaction_timeout"));
    assert_eq!(timed_err.class(), FailureClass::NotExecuted);
    assert!(!timed_err.may_have_executed());
}

#[tokio::test]
async fn cancellable_transaction_register_commit_rollback_and_cancel_on_sqlite() {
    let db = database().await;

    let raw = db.begin().await.unwrap();
    let tx = CancellableTransaction::register(&db, raw).await.unwrap();
    assert!(!tx.supports_cancel());
    assert_eq!(
        dialect(&tx).await.unwrap(),
        kxed_plugins::seaorm::SqlDialect::Sqlite
    );

    // 验证 Deref 保存点、ConnectionTrait 直接调用与正常提交完全兼容。
    let savepoint = tx.begin().await.unwrap();
    savepoint
        .execute_unprepared("INSERT INTO notes (body) VALUES ('sp')")
        .await
        .unwrap();
    savepoint.rollback().await.unwrap();

    tx.execute_unprepared("INSERT INTO notes (body) VALUES ('committed')")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(rows(&db).await, 1);

    let mut rb = CancellableTransaction::begin_on(&db).await.unwrap();
    let zero_err = rb.set_lock_wait_timeout(Duration::ZERO).await.unwrap_err();
    assert_eq!(zero_err.status(), StatusCode::BAD_REQUEST);
    let unsupported = rb
        .set_lock_wait_timeout(Duration::from_secs(1))
        .await
        .unwrap_err();
    assert_eq!(unsupported.code(), Some("database_backend_unsupported"));
    rb.execute_unprepared("INSERT INTO notes (body) VALUES ('rolled')")
        .await
        .unwrap();
    rb.rollback().await.unwrap();
    assert_eq!(rows(&db).await, 1);

    let raw = db.begin().await.unwrap();
    let cancel_tx = CancellableTransaction::register(&db, raw).await.unwrap();
    cancel_tx
        .execute_unprepared("INSERT INTO notes (body) VALUES ('cancelled')")
        .await
        .unwrap();
    let timed = tokio::time::timeout_at(
        tokio::time::Instant::now() + Duration::from_millis(10),
        tokio::time::sleep(Duration::from_millis(100)),
    )
    .await;
    assert!(timed.is_err());
    let confirmation = cancel_tx.cancel_and_rollback().await;
    assert_eq!(confirmation, RollbackConfirmation::Confirmed);
    assert_eq!(rows(&db).await, 1);
}
