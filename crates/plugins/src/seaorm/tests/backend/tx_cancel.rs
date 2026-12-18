//! 真实 TiDB/MySQL 上验证带超时事务的语句取消（`KILL [TIDB] QUERY`）、可等待回滚确认与失败连接隔离。
//! 需 `KXED_TEST_SEAORM_DATABASE_URL` 指向隔离测试库（例如本机 `mysql://root:@127.0.0.1:4000/<db>`）。

use super::proxy::Proxy;
use super::{config, scalar, server_with, session, unique_table};
use crate::seaorm::tests::metrics_support::Counters;
use crate::seaorm::{
    transaction_for, RollbackConfirmation, TimedTransactionError, TimeoutPhase,
    TransactionTimeoutOptions,
};
use kxed_core::testing::EVENT_LIMIT;
use sea_orm::sqlx::{self, Connection, MySqlConnection};
use sea_orm::{
    ConnectionTrait, DbBackend, IsolationLevel, Statement, TransactionOptions, TransactionTrait,
};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const LOCK_WAIT_ERROR: u16 = 3572;
pub(super) const TX_BUDGET: Duration = Duration::from_millis(20);
pub(super) const SHORT_CLEANUP: Duration = Duration::from_millis(120);
pub(super) const PROMPT_RETURN_BOUND: Duration = Duration::from_millis(500);

pub(super) fn mysql_stmt(sql: impl Into<String>) -> Statement {
    Statement::from_string(DbBackend::MySql, sql)
}

pub(super) async fn setup_lock_table(conn: &mut MySqlConnection, table: &str) {
    let create = format!("CREATE TABLE {table} (id BIGINT PRIMARY KEY, v BIGINT NOT NULL)");
    let seed = format!("INSERT INTO {table} VALUES (1, 0), (2, 0)");
    sqlx::query(sqlx::AssertSqlSafe(create))
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(seed))
        .execute(&mut *conn)
        .await
        .unwrap();
}

pub(super) async fn drop_lock_table(conn: &mut MySqlConnection, table: &str) {
    let drop_sql = format!("DROP TABLE IF EXISTS {table}");
    sqlx::query(sqlx::AssertSqlSafe(drop_sql))
        .execute(&mut *conn)
        .await
        .unwrap();
}

pub(super) async fn lock_row_is_free(conn: &mut MySqlConnection, table: &str, id: i64) -> bool {
    let mut tx = conn.begin().await.unwrap();
    let probe = format!("SELECT id FROM {table} WHERE id = {id} FOR UPDATE NOWAIT");
    let row = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(probe))
        .fetch_one(&mut *tx)
        .await;
    tx.rollback().await.unwrap();
    match row {
        Ok(found) if found == id => true,
        Err(sqlx::Error::Database(e))
            if e.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>()
                .is_some_and(|e| e.number() == LOCK_WAIT_ERROR) =>
        {
            false
        }
        other => panic!("unexpected NOWAIT probe outcome: {other:?}"),
    }
}

pub(super) async fn lock_a_is_free(conn: &mut MySqlConnection, table: &str) -> bool {
    lock_row_is_free(conn, table, 1).await
}

pub(super) async fn is_tidb(conn: &mut MySqlConnection) -> bool {
    let version: String = sqlx::query_scalar("SELECT CAST(@@version AS CHAR)")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    matches!(
        kxed_core::audit::SqlDialect::from_mysql_version(&version),
        kxed_core::audit::SqlDialect::TiDb
    )
}

pub(super) async fn session_is_alive(conn: &mut MySqlConnection, session_id: i64) -> bool {
    let sql =
        format!("SELECT 1 FROM INFORMATION_SCHEMA.PROCESSLIST WHERE ID = {session_id} LIMIT 1");
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_optional(&mut *conn)
        .await
        .unwrap()
        .is_some()
}

pub(super) async fn teardown_lock_test(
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

async fn run_blocked_ab(
    db: &sea_orm::DatabaseConnection,
    table: &str,
    options: TransactionTimeoutOptions,
) -> TimedTransactionError {
    let update_a = format!("UPDATE {table} SET v = 99 WHERE id = 1");
    let update_b = format!("UPDATE {table} SET v = 99 WHERE id = 2");
    transaction_for(db, options, |txn| async move {
        txn.execute_raw(mysql_stmt(update_a)).await?;
        txn.execute_raw(mysql_stmt(update_b)).await?;
        Ok::<(), kxed_core::AppErr>(())
    })
    .await
    .expect_err("blocked transaction must time out")
}

pub(super) async fn lock_row_b(blocker: &mut sqlx::Transaction<'_, sqlx::MySql>, table: &str) {
    let lock_b = format!("SELECT id FROM {table} WHERE id = 2 FOR UPDATE");
    sqlx::query(sqlx::AssertSqlSafe(lock_b))
        .fetch_one(&mut **blocker)
        .await
        .unwrap();
}

/// 复现基线：不经 `transaction_for` 仅用 `tokio::time::timeout` + `drop(tx)` 时，
/// 服务端在途语句未被同步取消，锁 A 在阻塞未释放期间仍被持有（第三连接 NOWAIT 报 3572）。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn raw_dropped_timed_out_tx_keeps_earlier_lock_until_blocker_releases() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_repro");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    setup_lock_table(&mut observer, &table).await;

    let db = config(&url, false).connect().await.unwrap();
    let mut blocker = blocker_conn.begin().await.unwrap();
    lock_row_b(&mut blocker, &table).await;
    assert!(lock_a_is_free(&mut observer, &table).await);

    let tx = db
        .begin_with_options(TransactionOptions {
            isolation_level: Some(IsolationLevel::ReadCommitted),
            ..TransactionOptions::default()
        })
        .await
        .unwrap();
    let update_a = format!("UPDATE {table} SET v = 99 WHERE id = 1");
    let update_b = format!("UPDATE {table} SET v = 99 WHERE id = 2");
    tx.execute_raw(mysql_stmt(update_a)).await.unwrap();
    assert!(!lock_a_is_free(&mut observer, &table).await);

    let timed = tokio::time::timeout(TX_BUDGET, tx.execute_raw(mysql_stmt(update_b))).await;
    assert!(timed.is_err(), "UPDATE on row 2 must block until timeout");
    drop(tx);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let still_held = !lock_a_is_free(&mut observer, &table).await;
    assert!(
        still_held,
        "without KILL QUERY, lock A stays held while row 2 blocker is active"
    );

    blocker.rollback().await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while !lock_a_is_free(&mut observer, &table).await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("lock A must release after blocker rolls back");

    teardown_lock_test(db, observer, blocker_conn, &table).await;
}

/// 修复验证：单连接池 + RC 隔离下，事务持锁 A 后写 B 阻塞并触发 20ms 超时；
/// 立即释放锁 A 且阻塞者回滚后 B 自由；TiDB 返回 `Isolated { session_terminated: true }` 并确认会话退出，
/// 非 TiDB MySQL 返回 `Confirmed` 并复用同会话。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn transaction_for_cancels_blocked_query_confirms_rollback_and_releases_lock_a() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_cancel");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    setup_lock_table(&mut observer, &table).await;
    let tidb = is_tidb(&mut observer).await;

    let counters = Counters::default();
    let _metrics_guard = metrics::set_default_local_recorder(&counters);
    let db = config(&url, false).connect().await.unwrap();
    let initial_session = session(&db).await;

    let mut blocker = blocker_conn.begin().await.unwrap();
    lock_row_b(&mut blocker, &table).await;
    assert!(lock_a_is_free(&mut observer, &table).await);

    let options = TransactionTimeoutOptions::new(TX_BUDGET)
        .with_isolation_level(IsolationLevel::ReadCommitted);

    let started = Instant::now();
    let err = run_blocked_ab(&db, &table, options).await;
    let returned_in = started.elapsed();

    let (phase, rollback) = match err {
        TimedTransactionError::TimedOut { phase, rollback } => (phase, rollback),
        other => panic!("expected TimedOut, got {other:?}"),
    };
    assert_eq!(phase, TimeoutPhase::Body);
    assert!(
        returned_in < PROMPT_RETURN_BOUND,
        "transaction_for must return promptly on budget expiry, took {returned_in:?}"
    );

    let confirmation = tokio::time::timeout(EVENT_LIMIT, rollback)
        .await
        .expect("rollback confirmation must settle within EVENT_LIMIT");
    if tidb {
        assert!(
            matches!(
                confirmation,
                RollbackConfirmation::Isolated {
                    session_terminated: true,
                    ..
                }
            ),
            "TiDB in-flight cancel must return Isolated with confirmed session termination, got {confirmation:?}"
        );
        assert!(confirmation.is_connection_discarded());
        assert!(
            !session_is_alive(&mut observer, initial_session).await,
            "TiDB session must already be gone before Isolated is reported"
        );
    } else {
        assert_eq!(confirmation, RollbackConfirmation::Confirmed);
    }

    assert!(
        lock_a_is_free(&mut observer, &table).await,
        "third connection NOWAIT must acquire lock A immediately while blocker still holds B"
    );

    let value_a = scalar(&db, format!("SELECT v FROM {table} WHERE id = 1")).await;
    assert_eq!(value_a, 0, "rolled-back write must not be visible");
    let next_session = session(&db).await;
    if tidb {
        assert_ne!(
            next_session, initial_session,
            "isolated TiDB session must be replaced by a fresh connection"
        );
        assert!(
            counters.value("kxed_database_release_close_total{reason=quarantined}") >= 1,
            "quarantined close metric must be recorded on TiDB isolation"
        );
    } else {
        assert_eq!(
            next_session, initial_session,
            "confirmed clean rollback must return the same session to pool"
        );
    }

    let commit_a = format!("UPDATE {table} SET v = 7 WHERE id = 1");
    transaction_for(&db, Duration::from_secs(2), |txn| async move {
        txn.execute_raw(mysql_stmt(commit_a)).await?;
        Ok::<(), kxed_core::AppErr>(())
    })
    .await
    .expect("fresh transaction on pool must commit");
    assert_eq!(
        scalar(&db, format!("SELECT v FROM {table} WHERE id = 1")).await,
        7
    );

    blocker.rollback().await.unwrap();
    assert!(
        lock_row_is_free(&mut observer, &table, 2).await,
        "after blocker rolls back, row B must be immediately free with no orphan lock from cancelled tx"
    );
    if tidb {
        assert_eq!(
            scalar(
                &db,
                "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED)"
            )
            .await,
            1,
            "replacement session fair locking variable must remain default"
        );
    }
    teardown_lock_test(db, observer, blocker_conn, &table).await;
}

/// 回滚阶段超时（经真实 TCP 代理扣住 `ROLLBACK` 回包）：
/// `rollback.await` 返回 `TimedOut`，连接被登记隔离并硬关闭（不回池），解冻后下一次借出获得新会话。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn transaction_for_isolates_connection_when_rollback_times_out() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_rb_to");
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

    let options = TransactionTimeoutOptions::new(TX_BUDGET)
        .with_cleanup(SHORT_CLEANUP)
        .with_isolation_level(IsolationLevel::ReadCommitted);
    let err = run_blocked_ab(&db, &table, options).await;

    let confirmation = tokio::time::timeout(EVENT_LIMIT, err.wait_rollback())
        .await
        .expect("rollback handle must settle")
        .expect("timed-out transaction must provide rollback confirmation");
    assert!(
        confirmation.is_timed_out(),
        "held ROLLBACK reply must produce TimedOut, got {confirmation:?}"
    );
    assert!(confirmation.is_connection_discarded());

    proxy.thaw();
    blocker.rollback().await.unwrap();

    let next_session = tokio::time::timeout(EVENT_LIMIT, session(&db))
        .await
        .expect("pool must open a replacement connection");
    assert_ne!(
        next_session, initial_session,
        "quarantined connection must never be returned to pool"
    );
    assert_eq!(
        counters.value("kxed_database_release_close_total{reason=quarantined}"),
        1,
        "quarantined close metric must be recorded"
    );
    assert_eq!(
        scalar(&db, format!("SELECT v FROM {table} WHERE id = 1")).await,
        0
    );

    teardown_lock_test(db, observer, blocker_conn, &table).await;
}

/// 闭包把事务句柄泄露到外部时，超时清理无法直接回收句柄，但仍隔离连接并终止服务端会话释放锁 A，
/// 句柄最终释放后该连接绝不回池，连接池自动建立新会话恢复服务。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn transaction_for_isolates_connection_and_releases_lock_when_handle_leaks() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_leak");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    setup_lock_table(&mut observer, &table).await;

    let counters = Counters::default();
    let _metrics_guard = metrics::set_default_local_recorder(&counters);
    let db = config(&url, false).connect().await.unwrap();
    let initial_session = session(&db).await;

    let mut blocker = blocker_conn.begin().await.unwrap();
    lock_row_b(&mut blocker, &table).await;

    let leaked = std::sync::Arc::new(Mutex::new(None));
    let leaked_in = leaked.clone();
    let update_a = format!("UPDATE {table} SET v = 99 WHERE id = 1");
    let update_b = format!("UPDATE {table} SET v = 99 WHERE id = 2");
    let options = TransactionTimeoutOptions::new(TX_BUDGET)
        .with_isolation_level(IsolationLevel::ReadCommitted);

    let err = transaction_for(&db, options, move |txn| async move {
        *leaked_in.lock().unwrap() = Some(txn.clone());
        txn.execute_raw(mysql_stmt(update_a)).await?;
        txn.execute_raw(mysql_stmt(update_b)).await?;
        Ok::<(), kxed_core::AppErr>(())
    })
    .await
    .expect_err("blocked transaction must time out");

    let confirmation = tokio::time::timeout(EVENT_LIMIT, err.wait_rollback())
        .await
        .expect("rollback handle must settle")
        .expect("timed-out transaction must provide rollback confirmation");
    assert!(
        confirmation.is_isolated(),
        "leaked handle must produce Isolated, got {confirmation:?}"
    );
    assert!(confirmation.is_connection_discarded());

    tokio::time::timeout(EVENT_LIMIT, async {
        while !lock_a_is_free(&mut observer, &table).await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("server session kill must release lock A even while blocker holds B");

    *leaked.lock().unwrap() = None;
    let next_session = tokio::time::timeout(EVENT_LIMIT, session(&db))
        .await
        .expect("pool must replace isolated connection once handle drops");
    assert_ne!(
        next_session, initial_session,
        "isolated connection must not be reused"
    );
    assert_eq!(
        counters.value("kxed_database_release_close_total{reason=quarantined}"),
        1
    );

    blocker.rollback().await.unwrap();
    assert!(
        lock_row_is_free(&mut observer, &table, 2).await,
        "after blocker rolls back, row B must be immediately free with no orphan lock from cancelled tx"
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED)"
        )
        .await,
        1,
        "pooled session fair locking variable must be restored after transaction"
    );
    teardown_lock_test(db, observer, blocker_conn, &table).await;
}

/// 代理在取消回滚阶段主动断开连接（模拟真实网络中断/会话异常终止导致回滚失败）：
/// `rollback.await` 返回 `Isolated`，连接被隔离丢弃不回池，随后连接池重建新会话正常执行。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn transaction_for_isolates_connection_when_rollback_fails_on_broken_session() {
    let url = server_with("mysql");
    let table = unique_table("kxed_tx_rb_err");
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

    let options = TransactionTimeoutOptions::new(TX_BUDGET)
        .with_isolation_level(IsolationLevel::ReadCommitted);
    let err = run_blocked_ab(&db, &table, options).await;

    tokio::time::timeout(EVENT_LIMIT, async {
        while !proxy.holds() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("proxy must intercept ROLLBACK packet before severing");
    proxy.sever();

    let confirmation = tokio::time::timeout(EVENT_LIMIT, err.wait_rollback())
        .await
        .expect("rollback handle must settle after sever")
        .expect("timed-out transaction must provide rollback confirmation");
    assert!(
        confirmation.is_isolated(),
        "severed ROLLBACK must produce Isolated, got {confirmation:?}"
    );
    assert!(confirmation.is_connection_discarded());

    blocker.rollback().await.unwrap();
    let next_session = tokio::time::timeout(EVENT_LIMIT, session(&db))
        .await
        .expect("pool must open a replacement session after isolation");
    assert_ne!(
        next_session, initial_session,
        "isolated broken session must never be returned to pool"
    );
    assert!(
        counters.value("kxed_database_release_close_total{reason=quarantined}") >= 1,
        "quarantined close metric must be recorded"
    );

    teardown_lock_test(db, observer, blocker_conn, &table).await;
}
