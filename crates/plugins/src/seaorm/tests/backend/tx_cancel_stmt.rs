//! 真实 TiDB/MySQL 上验证自管事务单条语句 `timeout_at` 超时取消、无 B 残余锁与准确 Confirmed/Isolated 语义。
//! 需 `KXED_TEST_SEAORM_DATABASE_URL` 指向隔离测试库（例如本机 `mysql://root:@127.0.0.1:4000/<db>`）。

use super::proxy::Proxy;
use super::tx_cancel::{
    drop_lock_table, lock_a_is_free, lock_row_b, lock_row_is_free, mysql_stmt, setup_lock_table,
    PROMPT_RETURN_BOUND, SHORT_CLEANUP, TX_BUDGET,
};
use super::{config, scalar, server_with, session, unique_table};
use crate::seaorm::tests::metrics_support::Counters;
use crate::seaorm::{CancellableTransaction, RollbackConfirmation};
use kxed_core::testing::EVENT_LIMIT;
use sea_orm::sqlx::{Connection, MySqlConnection};
use sea_orm::{ConnectionTrait, IsolationLevel, TransactionOptions, TransactionTrait};
use std::time::{Duration, Instant};

const PRE_STEP_WORK: Duration = Duration::from_millis(35);
const UNBLOCKED_STEP_BUDGET: Duration = Duration::from_secs(2);

pub(super) async fn begin_rc_registered(
    db: &sea_orm::DatabaseConnection,
) -> CancellableTransaction {
    let raw = db
        .begin_with_options(TransactionOptions {
            isolation_level: Some(IsolationLevel::ReadCommitted),
            ..TransactionOptions::default()
        })
        .await
        .unwrap();
    CancellableTransaction::register(db, raw).await.unwrap()
}

async fn session_fair_locking(db: &sea_orm::DatabaseConnection) -> i64 {
    scalar(
        db,
        "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED)",
    )
    .await
}

async fn teardown(
    db: sea_orm::DatabaseConnection,
    mut observer: MySqlConnection,
    blocker_conn: MySqlConnection,
    table: &str,
) {
    db.close().await.unwrap();
    drop_lock_table(&mut observer, table).await;
    blocker_conn.close().await.unwrap();
    observer.close().await.unwrap();
}

/// 已开始的自管事务提前登记会话：前置持锁超过 20ms 不受影响，闭包内单条语句 `timeout_at` 触发后发取消并确认回滚；
/// 阻塞未解除时 A 立即释放，阻塞者 ROLLBACK 后 B 也立即自由（不被已取消事务拿走），会话变量恢复原值且复用同会话。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_closure_timeout_at_cancels_query_and_releases_both_locks() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_stmt_ok");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    setup_lock_table(&mut observer, &table).await;

    let db = config(&url, false).connect().await.unwrap();
    let initial_session = session(&db).await;
    let initial_fair = session_fair_locking(&db).await;

    let mut blocker = blocker_conn.begin().await.unwrap();
    lock_row_b(&mut blocker, &table).await;
    assert!(lock_a_is_free(&mut observer, &table).await);

    let tx = begin_rc_registered(&db).await;
    assert!(tx.supports_cancel());
    assert!(tx.can_confirm_after_cancel());

    let update_a = format!("UPDATE {table} SET v = 99 WHERE id = 1");
    let update_b = format!("UPDATE {table} SET v = 99 WHERE id = 2");
    tx.execute_raw(mysql_stmt(update_a)).await.unwrap();
    assert!(!lock_a_is_free(&mut observer, &table).await);

    // 模拟前置排队与会话读取超过 20ms，主事务不应因此误中断。
    tokio::time::sleep(PRE_STEP_WORK).await;

    let started = Instant::now();
    let admission_step = || async {
        let deadline = tokio::time::Instant::now() + TX_BUDGET;
        tokio::time::timeout_at(deadline, tx.execute_raw(mysql_stmt(update_b))).await
    };
    let step_result = admission_step().await;
    let step_elapsed = started.elapsed();
    assert!(
        step_result.is_err(),
        "blocked statement must hit timeout_at"
    );

    let cancel_started = Instant::now();
    let rollback = tx.cancel_and_rollback();
    assert!(cancel_started.elapsed() < PROMPT_RETURN_BOUND);
    assert!(step_elapsed < PROMPT_RETURN_BOUND);

    let confirmation = tokio::time::timeout(EVENT_LIMIT, rollback)
        .await
        .expect("rollback confirmation must settle within EVENT_LIMIT");
    assert_eq!(confirmation, RollbackConfirmation::Confirmed);

    assert!(
        lock_a_is_free(&mut observer, &table).await,
        "third connection NOWAIT must acquire lock A immediately while blocker still holds B"
    );
    blocker.rollback().await.unwrap();
    assert!(
        lock_row_is_free(&mut observer, &table, 2).await,
        "after blocker rolls back, row B must be immediately free with no orphan lock"
    );
    assert_eq!(
        scalar(&db, format!("SELECT v FROM {table} WHERE id = 1")).await,
        0
    );
    assert_eq!(session(&db).await, initial_session);
    assert_eq!(session_fair_locking(&db).await, initial_fair);

    teardown(db, observer, blocker_conn, &table).await;
}

/// 当 TiDB 未能确认关闭 fair locking 时，取消在途语句绝不谎报 `Confirmed`，而是先回滚释放 A、再隔离连接并终止会话。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_isolates_and_terminates_when_fair_locking_unconfirmed() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_stmt_fl");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    setup_lock_table(&mut observer, &table).await;

    let counters = Counters::default();
    let _metrics_guard = metrics::set_default_local_recorder(&counters);
    let db = config(&url, false).connect().await.unwrap();
    let initial_session = session(&db).await;

    let mut blocker = blocker_conn.begin().await.unwrap();
    lock_row_b(&mut blocker, &table).await;

    let mut tx = begin_rc_registered(&db).await;
    tx.force_fair_locking_unconfirmed_for_test();
    assert!(!tx.can_confirm_after_cancel());

    tx.execute_raw(mysql_stmt(format!(
        "UPDATE {table} SET v = 99 WHERE id = 1"
    )))
    .await
    .unwrap();
    let timed = tokio::time::timeout_at(
        tokio::time::Instant::now() + TX_BUDGET,
        tx.execute_raw(mysql_stmt(format!(
            "UPDATE {table} SET v = 99 WHERE id = 2"
        ))),
    )
    .await;
    assert!(timed.is_err());

    let confirmation = tokio::time::timeout(EVENT_LIMIT, tx.cancel_and_rollback())
        .await
        .expect("rollback handle must settle");
    assert!(
        matches!(
            confirmation,
            RollbackConfirmation::Isolated {
                session_terminated: true,
                ..
            }
        ),
        "unconfirmed fair locking cancel must return Isolated with session_terminated=true, got {confirmation:?}"
    );
    assert!(confirmation.is_connection_discarded());
    assert!(
        lock_a_is_free(&mut observer, &table).await,
        "explicit rollback before isolation must release lock A immediately"
    );

    let next_session = tokio::time::timeout(EVENT_LIMIT, session(&db))
        .await
        .expect("pool must open replacement connection");
    assert_ne!(next_session, initial_session);
    assert!(counters.value("kxed_database_release_close_total{reason=quarantined}") >= 1);

    blocker.rollback().await.unwrap();
    teardown(db, observer, blocker_conn, &table).await;
}

/// 代理在 `ROLLBACK` 阶段断连模拟回滚失败：返回 `Isolated`，连接隔离硬关闭不回池，换新会话恢复。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_isolates_connection_when_rollback_fails() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_stmt_err");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    setup_lock_table(&mut observer, &table).await;

    let counters = Counters::default();
    let _metrics_guard = metrics::set_default_local_recorder(&counters);
    let proxy = Proxy::holding(&url, Some(b"ROLLBACK")).await;
    let db = config(&proxy.url, false).connect().await.unwrap();
    let initial_session = session(&db).await;

    let mut blocker = blocker_conn.begin().await.unwrap();
    lock_row_b(&mut blocker, &table).await;

    let tx = begin_rc_registered(&db).await;
    tx.execute_raw(mysql_stmt(format!(
        "UPDATE {table} SET v = 99 WHERE id = 1"
    )))
    .await
    .unwrap();
    let timed = tokio::time::timeout_at(
        tokio::time::Instant::now() + TX_BUDGET,
        tx.execute_raw(mysql_stmt(format!(
            "UPDATE {table} SET v = 99 WHERE id = 2"
        ))),
    )
    .await;
    assert!(timed.is_err());
    let rollback = tx.cancel_and_rollback();

    tokio::time::timeout(EVENT_LIMIT, async {
        while !proxy.holds() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("proxy must intercept ROLLBACK packet before severing");
    proxy.sever();

    let confirmation = tokio::time::timeout(EVENT_LIMIT, rollback)
        .await
        .expect("rollback handle must settle after sever");
    assert!(confirmation.is_isolated());
    assert!(confirmation.is_connection_discarded());

    blocker.rollback().await.unwrap();
    let next_session = tokio::time::timeout(EVENT_LIMIT, session(&db))
        .await
        .expect("pool must open replacement session");
    assert_ne!(next_session, initial_session);
    assert!(counters.value("kxed_database_release_close_total{reason=quarantined}") >= 1);
    assert_eq!(
        scalar(&db, format!("SELECT v FROM {table} WHERE id = 1")).await,
        0
    );

    teardown(db, observer, blocker_conn, &table).await;
}

/// 代理扣住 `ROLLBACK` 回包导致清理超时：返回 `TimedOut`，连接隔离硬关闭不回池，解冻后换新会话。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_isolates_connection_when_rollback_times_out() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_stmt_to");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    setup_lock_table(&mut observer, &table).await;

    let counters = Counters::default();
    let _metrics_guard = metrics::set_default_local_recorder(&counters);
    let proxy = Proxy::holding(&url, Some(b"ROLLBACK")).await;
    let db = config(&proxy.url, false).connect().await.unwrap();
    let initial_session = session(&db).await;

    let mut blocker = blocker_conn.begin().await.unwrap();
    lock_row_b(&mut blocker, &table).await;

    let tx = begin_rc_registered(&db).await.with_cleanup(SHORT_CLEANUP);
    tx.execute_raw(mysql_stmt(format!(
        "UPDATE {table} SET v = 99 WHERE id = 1"
    )))
    .await
    .unwrap();
    let timed = tokio::time::timeout_at(
        tokio::time::Instant::now() + TX_BUDGET,
        tx.execute_raw(mysql_stmt(format!(
            "UPDATE {table} SET v = 99 WHERE id = 2"
        ))),
    )
    .await;
    assert!(timed.is_err());

    let confirmation = tokio::time::timeout(EVENT_LIMIT, tx.cancel_and_rollback())
        .await
        .expect("rollback handle must settle within EVENT_LIMIT");
    assert!(confirmation.is_timed_out());
    assert!(confirmation.is_connection_discarded());

    proxy.thaw();
    blocker.rollback().await.unwrap();
    let next_session = tokio::time::timeout(EVENT_LIMIT, session(&db))
        .await
        .expect("pool must open replacement session");
    assert_ne!(next_session, initial_session);
    assert_eq!(
        counters.value("kxed_database_release_close_total{reason=quarantined}"),
        1
    );

    teardown(db, observer, blocker_conn, &table).await;
}

/// 正常路径兼容：提前登记后 `commit` 与 `rollback` 正常工作、会话变量恢复原值且复用同一会话。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_normal_commit_and_rollback_stay_compatible() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_stmt_commit");
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    setup_lock_table(&mut observer, &table).await;

    let db = config(&url, false).connect().await.unwrap();
    let initial_session = session(&db).await;
    let initial_fair = session_fair_locking(&db).await;

    let tx = begin_rc_registered(&db).await;
    tx.execute_raw(mysql_stmt(format!(
        "UPDATE {table} SET v = 11 WHERE id = 1"
    )))
    .await
    .unwrap();
    tokio::time::timeout_at(
        tokio::time::Instant::now() + UNBLOCKED_STEP_BUDGET,
        tx.execute_raw(mysql_stmt(format!(
            "UPDATE {table} SET v = 22 WHERE id = 2"
        ))),
    )
    .await
    .expect("unblocked statement must complete within budget")
    .unwrap();
    tx.commit().await.unwrap();

    assert_eq!(
        scalar(&db, format!("SELECT v FROM {table} WHERE id = 1")).await,
        11
    );
    assert_eq!(
        scalar(&db, format!("SELECT v FROM {table} WHERE id = 2")).await,
        22
    );
    assert_eq!(session(&db).await, initial_session);
    assert_eq!(session_fair_locking(&db).await, initial_fair);

    let rb = CancellableTransaction::begin_on(&db).await.unwrap();
    rb.execute_raw(mysql_stmt(format!(
        "UPDATE {table} SET v = 99 WHERE id = 1"
    )))
    .await
    .unwrap();
    rb.rollback().await.unwrap();
    assert_eq!(
        scalar(&db, format!("SELECT v FROM {table} WHERE id = 1")).await,
        11
    );
    assert_eq!(session(&db).await, initial_session);
    assert_eq!(session_fair_locking(&db).await, initial_fair);

    db.close().await.unwrap();
    drop_lock_table(&mut observer, &table).await;
    observer.close().await.unwrap();
}
