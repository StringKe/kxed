//! `transaction(db, attempts, work)`：`database_busy` 回滚后整段重放，非冲突错误回滚后直接返回，次数耗尽时返回末次错误。
#![cfg(feature = "seaorm-sqlite")]

use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, CallFailure, FailureClass, StatusCode};
use kxed_plugins::seaorm::sea_orm::{
    ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
};
use kxed_plugins::seaorm::{transaction, AppCtxDatabase};
use std::sync::atomic::{AtomicU32, Ordering};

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
