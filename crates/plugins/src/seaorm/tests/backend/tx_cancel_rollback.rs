use super::proxy::Proxy;
use super::tx_cancel::{
    SHORT_CLEANUP, TX_BUDGET, is_tidb, lock_a_is_free, lock_row_b, lock_row_is_free, mysql_stmt,
    run_blocked_ab, setup_lock_table, teardown_lock_test,
};
use super::{config, scalar, server_with, session, unique_table};
use crate::seaorm::tests::metrics_support::Counters;
use crate::seaorm::{TransactionTimeoutOptions, transaction_for};
use kxed_core::testing::EVENT_LIMIT;
use sea_orm::sqlx::{Connection, MySqlConnection};
use sea_orm::{ConnectionTrait, IsolationLevel};
use std::sync::Mutex;
use std::time::Duration;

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
    if is_tidb(&mut observer).await {
        assert_eq!(
            scalar(
                &db,
                "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED)"
            )
            .await,
            1,
            "pooled session fair locking variable must be restored after transaction"
        );
    }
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
