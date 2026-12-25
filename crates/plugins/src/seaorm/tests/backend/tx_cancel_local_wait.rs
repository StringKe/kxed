//! 真实 TiDB/MySQL 上验证事务局部锁等待上限（`innodb_lock_wait_timeout`）、未恢复脏会话隔离与跨后端错配拒绝。
//! 需 `KXED_TEST_SEAORM_DATABASE_URL` 指向隔离测试库（例如本机 `mysql://root:@127.0.0.1:4000/<db>`）。

use super::tx_cancel::{
    drop_lock_table, lock_a_is_free, lock_row_b, lock_row_is_free, mysql_stmt, setup_lock_table,
};
use super::tx_cancel_stmt::begin_rc_registered;
use super::{config, scalar, server_with, session, unique_table};
use crate::seaorm::tests::metrics_support::Counters;
use crate::seaorm::{
    CancellableTransaction, RollbackConfirmation, TransactionTimeoutOptions, transaction_for,
};
use kxed_core::testing::EVENT_LIMIT;
use sea_orm::sqlx::{Connection, MySqlConnection};
use sea_orm::{ConnectionTrait, IsolationLevel};
use std::time::{Duration, Instant};

const LOCAL_LOCK_WAIT: Duration = Duration::from_secs(1);
const LOCAL_LOCK_WAIT_BOUND: Duration = Duration::from_secs(4);
const TX_OUTER_BUDGET: Duration = Duration::from_secs(5);

async fn session_lock_wait_secs(db: &sea_orm::DatabaseConnection) -> i64 {
    scalar(
        db,
        "SELECT CAST(@@SESSION.innodb_lock_wait_timeout AS SIGNED)",
    )
    .await
}

/// 事务局部锁等待上限（`set_lock_wait_timeout` / `with_lock_wait_timeout`）：
/// 阻塞写 B 在 1s 内由 TiDB 自身报 1205 短路返回，阻塞者回滚后 B 立即自由，结束后会话变量恢复且全局配置不变。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_local_lock_wait_timeout_short_circuits_and_restores_session() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_stmt_lwt");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    setup_lock_table(&mut observer, &table).await;

    let db = config(&url, false).connect().await.unwrap();
    let initial_session = session(&db).await;
    let initial_wait = session_lock_wait_secs(&db).await;
    let global_before = scalar(
        &db,
        "SELECT CAST(@@GLOBAL.innodb_lock_wait_timeout AS SIGNED)",
    )
    .await;

    let mut blocker = blocker_conn.begin().await.unwrap();
    lock_row_b(&mut blocker, &table).await;

    let mut tx = begin_rc_registered(&db).await;
    tx.set_lock_wait_timeout(LOCAL_LOCK_WAIT).await.unwrap();
    tx.execute_raw(mysql_stmt(format!(
        "UPDATE {table} SET v = 99 WHERE id = 1"
    )))
    .await
    .unwrap();

    let started = Instant::now();
    let err = tx
        .execute_raw(mysql_stmt(format!(
            "UPDATE {table} SET v = 99 WHERE id = 2"
        )))
        .await
        .expect_err("blocked write must hit 1s local innodb_lock_wait_timeout");
    let elapsed = started.elapsed();
    assert!(
        elapsed < LOCAL_LOCK_WAIT_BOUND,
        "local lock wait timeout must short-circuit near 1s, took {elapsed:?}"
    );
    assert!(
        err.to_string().contains("1205") || err.to_string().contains("Lock wait timeout"),
        "expected 1205 lock wait timeout error, got {err}"
    );
    tx.rollback().await.unwrap();

    assert!(lock_a_is_free(&mut observer, &table).await);
    assert_eq!(session(&db).await, initial_session);
    assert_eq!(session_lock_wait_secs(&db).await, initial_wait);

    let options = TransactionTimeoutOptions::new(TX_OUTER_BUDGET)
        .with_isolation_level(IsolationLevel::ReadCommitted)
        .with_lock_wait_timeout(LOCAL_LOCK_WAIT);
    let update_b = format!("UPDATE {table} SET v = 99 WHERE id = 2");
    let timed_err = transaction_for(&db, options, |txn| async move {
        txn.execute_raw(mysql_stmt(update_b)).await?;
        Ok::<(), kxed_core::AppErr>(())
    })
    .await
    .expect_err("transaction_for with 1s lock_wait_timeout must fail with 1205");
    assert_eq!(
        timed_err.wait_rollback().await,
        Some(RollbackConfirmation::Confirmed)
    );

    blocker.rollback().await.unwrap();
    assert!(
        lock_row_is_free(&mut observer, &table, 2).await,
        "after 1205 timeout and blocker rollback, row B must be immediately free"
    );
    assert_eq!(session_lock_wait_secs(&db).await, initial_wait);
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(@@GLOBAL.innodb_lock_wait_timeout AS SIGNED)"
        )
        .await,
        global_before
    );

    db.close().await.unwrap();
    drop_lock_table(&mut observer, &table).await;
    blocker_conn.close().await.unwrap();
    observer.close().await.unwrap();
}

/// 修改了会话变量的自管事务若未调用 commit/rollback/cancel 直接被丢弃，RAII 守卫必须隔离该连接不让脏会话回池。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_unrestored_drop_isolates_dirty_session_connection() {
    let url = server_with("mysql");
    let counters = Counters::default();
    let _metrics_guard = metrics::set_default_local_recorder(&counters);
    let db = config(&url, false).connect().await.unwrap();
    let initial_session = session(&db).await;
    let initial_wait = session_lock_wait_secs(&db).await;

    let mut tx = CancellableTransaction::begin_on(&db).await.unwrap();
    tx.set_lock_wait_timeout(LOCAL_LOCK_WAIT).await.unwrap();
    drop(tx);

    let next_session = tokio::time::timeout(EVENT_LIMIT, session(&db))
        .await
        .expect("pool must open replacement connection");
    assert_ne!(next_session, initial_session);
    assert_eq!(session_lock_wait_secs(&db).await, initial_wait);
    assert_eq!(
        counters.value("kxed_database_release_close_total{reason=quarantined}"),
        1
    );

    db.close().await.unwrap();
}

/// 错配保护：向 `CancellableTransaction::register` 传入与事务后端不一致的连接池时直接拒绝。
#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_register_rejects_mismatched_backend() {
    use sea_orm::TransactionTrait;
    let url = server_with("mysql");
    let mysql_db = config(&url, false).connect().await.unwrap();
    let sqlite_db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();

    let raw = mysql_db.begin().await.unwrap();
    let err = CancellableTransaction::register(&sqlite_db, raw)
        .await
        .expect_err("mismatched backend pool must be rejected");
    assert_eq!(err.status(), kxed_core::StatusCode::INTERNAL_SERVER_ERROR);

    mysql_db.close().await.unwrap();
    sqlite_db.close().await.unwrap();
}
