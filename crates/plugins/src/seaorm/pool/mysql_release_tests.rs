use super::fake_mysql_server::FakeMysqlServer;
use super::mysql_release::MysqlReleaseState;
use super::release::TIDB_RESET_SNAPSHOT_SQL;
use crate::seaorm::tests::metrics_support::Counters;
use kxed_core::testing::EVENT_LIMIT;
use sea_orm::sqlx::mysql::MySqlPool;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

const CANCEL_BEGIN_AFTER: Duration = Duration::from_millis(80);
const CLOCK_TICK_SETTLE: Duration = Duration::from_millis(5);

async fn wait_idle(pool: &MySqlPool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while pool.num_idle() != 1 {
            tokio::time::sleep(CLOCK_TICK_SETTLE).await;
        }
    })
    .await
    .expect("connection must return to pool");
}

#[tokio::test]
async fn clean_tidb_and_mysql_releases_issue_zero_extra_sql_round_trips() {
    for (version, is_tidb) in [("8.0.11-TiDB-v8.1.0", true), ("8.0.39", false)] {
        let server = FakeMysqlServer::start(version).await;
        let state = Arc::new(MysqlReleaseState::new());
        let pool = server.connect_pool(state, false, is_tidb).await;

        let before = server.query_count();
        let val: (i64,) = sea_orm::sqlx::raw_sql("SELECT 1")
            .fetch_one(&pool)
            .await
            .map(|r| (sea_orm::sqlx::Row::try_get(&r, 0).unwrap(),))
            .unwrap();
        assert_eq!(val.0, 1);
        wait_idle(&pool).await;

        let issued = server.queries_since(before);
        assert_eq!(issued, vec!["SELECT 1".to_owned()], "version={version}");
        assert_eq!(server.connections(), 1, "clean release keeps connection");
        pool.close().await;
    }
}

#[tokio::test]
async fn tidb_snapshot_active_and_leaked_states_reset_and_recover_zero_rtt() {
    let server = FakeMysqlServer::start("8.0.11-TiDB-v8.1.0").await;
    let state = Arc::new(MysqlReleaseState::new());
    let counters = Counters::default();
    let _metrics_guard = metrics::set_default_local_recorder(&counters);
    let pool = server.connect_pool(state.clone(), false, true).await;

    // 1. 活跃 tidb_snapshot 期间归还：发送 SET SESSION tidb_snapshot = ''，不发 ROLLBACK 或 SELECT CAST。
    let mut guard = state.enter_tidb_snapshot();
    let before = server.query_count();
    sea_orm::sqlx::raw_sql("SELECT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    wait_idle(&pool).await;
    assert_eq!(
        server.queries_since(before),
        vec!["SELECT 1".to_owned(), TIDB_RESET_SNAPSHOT_SQL.to_owned()]
    );
    guard.mark_clean();
    drop(guard);

    // 2. 复位完毕后再次归还：恢复 0 条额外 SQL。
    let before = server.query_count();
    sea_orm::sqlx::raw_sql("SELECT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    wait_idle(&pool).await;
    assert_eq!(server.queries_since(before), vec!["SELECT 1".to_owned()]);

    // 3. 未 mark_clean 直接丢弃（模拟异常泄漏）：旧连接归还时复位并关闭，随后新建连接恢复 0 RTT。
    let leaked = state.enter_tidb_snapshot();
    drop(leaked);
    let before = server.query_count();
    sea_orm::sqlx::raw_sql("SELECT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    wait_idle(&pool).await;
    assert_eq!(
        server.queries_since(before),
        vec!["SELECT 1".to_owned(), TIDB_RESET_SNAPSHOT_SQL.to_owned()]
    );
    assert_eq!(
        counters.value("kxed_database_release_close_total{reason=dirty_session}"),
        1
    );
    assert!(
        server.connections() >= 2,
        "leaked connection must be replaced"
    );

    tokio::time::sleep(CLOCK_TICK_SETTLE).await;
    let before = server.query_count();
    sea_orm::sqlx::raw_sql("SELECT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    wait_idle(&pool).await;
    assert_eq!(server.queries_since(before), vec!["SELECT 1".to_owned()]);
    pool.close().await;
}

#[tokio::test]
async fn dropped_tx_cancelled_begin_writable_and_desync_preserve_safety_invariants() {
    let server = FakeMysqlServer::start("8.0.11-TiDB-v8.1.0").await;
    let state = Arc::new(MysqlReleaseState::new());
    let pool = server.connect_pool(state.clone(), false, true).await;

    // 1. 未提交事务直接 drop：should_flush 触发 ROLLBACK + 序号校验。
    let before = server.query_count();
    let tx = pool.begin().await.unwrap();
    drop(tx);
    wait_idle(&pool).await;
    let issued = server.queries_since(before);
    assert!(issued.iter().any(|s| s == "ROLLBACK"), "{issued:?}");
    assert!(
        issued.iter().any(|s| s.starts_with("SELECT CAST(")),
        "{issued:?}"
    );
    assert!(
        issued
            .iter()
            .all(|s| !s.to_ascii_uppercase().contains("SET TRANSACTION"))
    );

    // 2. 被取消的 BEGIN：flush 检测到异步等待并触发 ROLLBACK + 序号校验。
    server.state.hold_begin.store(true, Ordering::Release);
    let before = server.query_count();
    let timed_out = tokio::time::timeout(CANCEL_BEGIN_AFTER, pool.begin()).await;
    assert!(timed_out.is_err());
    server.state.release_begin.notify_one();
    wait_idle(&pool).await;
    let issued = server.queries_since(before);
    assert!(issued.iter().any(|s| s == "ROLLBACK"), "{issued:?}");
    assert!(
        issued.iter().any(|s| s.starts_with("SELECT CAST(")),
        "{issued:?}"
    );

    // 3. 回包错位校验（如健康检查 ping 超时取消）：mark_reply_sync_check 触发序号校验并关闭错位连接。
    let counters = Counters::default();
    let _metrics_guard = metrics::set_default_local_recorder(&counters);
    server.state.corrupt_sequence.store(true, Ordering::Release);
    state.mark_reply_sync_check();
    sea_orm::sqlx::raw_sql("SELECT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    wait_idle(&pool).await;
    assert_eq!(
        counters.value("kxed_database_release_close_total{reason=error}"),
        1
    );
    pool.close().await;

    // 4. writable=true 且服务端 read_only=1：仅发 read_only 检查并关闭连接。
    let ro_server = FakeMysqlServer::start("8.0.39").await;
    ro_server.state.read_only.store(1, Ordering::Release);
    let ro_pool = ro_server
        .connect_pool(Arc::new(MysqlReleaseState::new()), true, false)
        .await;
    let before = ro_server.query_count();
    sea_orm::sqlx::raw_sql("SELECT 1")
        .fetch_one(&ro_pool)
        .await
        .unwrap();
    wait_idle(&ro_pool).await;
    let issued = ro_server.queries_since(before);
    assert_eq!(
        issued,
        vec![
            "SELECT 1".to_owned(),
            "SELECT CAST(@@global.read_only AS SIGNED)".to_owned(),
        ]
    );
    assert_eq!(
        counters.value("kxed_database_release_close_total{reason=read_only}"),
        1
    );
    ro_pool.close().await;
}

#[tokio::test]
async fn begin_transaction_on_tidb_never_emits_set_transaction() {
    let server = FakeMysqlServer::start("8.0.11-TiDB-v8.1.0").await;
    let state = Arc::new(MysqlReleaseState::new());
    let pool = server.connect_pool(state, false, true).await;
    let db = sea_orm::SqlxMySqlConnector::from_sqlx_mysql_pool(pool.clone());

    let before = server.query_count();
    let txn = crate::seaorm::begin_transaction(&db).await.unwrap();
    txn.commit().await.unwrap();
    wait_idle(&pool).await;

    let issued = server.queries_since(before);
    assert!(
        issued.iter().all(|sql| {
            !sql.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_uppercase()
                .contains("SET TRANSACTION")
        }),
        "begin_transaction must never emit SET TRANSACTION on TiDB: {issued:?}"
    );
    assert!(
        issued.iter().any(|sql| sql.eq_ignore_ascii_case("BEGIN")),
        "{issued:?}"
    );
    assert!(
        issued.iter().any(|sql| sql.eq_ignore_ascii_case("COMMIT")),
        "{issued:?}"
    );
    pool.close().await;
}
