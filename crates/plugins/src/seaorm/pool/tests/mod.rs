mod mock_server;
mod wire;

use super::tidb_preset::{
    TIDB_PRESET_FAIR_LOCKING_SET_SQL, TIDB_PRESET_ISOLATION_SET_SQL,
    TIDB_PRESET_VERIFY_ISOLATION_SQL, TIDB_PRESET_VERIFY_SQL,
};
use crate::seaorm::{
    CancellableTransaction, TransactionTimeoutOptions, begin_transaction_with_options,
    transaction_for,
};
use mock_server::PresetMockServer;
use sea_orm::{IsolationLevel, TransactionOptions};
use std::sync::atomic::Ordering;
use std::time::Duration;

fn rc_options() -> TransactionOptions {
    TransactionOptions {
        isolation_level: Some(IsolationLevel::ReadCommitted),
        ..TransactionOptions::default()
    }
}

#[tokio::test]
async fn preset_named_pool_elides_three_round_trips_and_leaves_plain_pool_unchanged() {
    let server = PresetMockServer::start("8.0.11-TiDB-v8.5.8").await;

    let connect_mark = server.mark();
    let preset_db = server
        .connect_named("admission", true, Some("reject"))
        .await
        .unwrap();
    let connect_sqls = server.sqls_since(connect_mark);
    assert!(
        connect_sqls
            .iter()
            .any(|s| s == TIDB_PRESET_ISOLATION_SET_SQL)
    );
    assert!(
        connect_sqls
            .iter()
            .any(|s| s == TIDB_PRESET_FAIR_LOCKING_SET_SQL)
    );
    assert!(connect_sqls.iter().any(|s| s == TIDB_PRESET_VERIFY_SQL));
    assert!(
        connect_sqls
            .iter()
            .all(|s| !s.to_ascii_uppercase().contains("SET GLOBAL"))
    );

    let mark = server.mark();
    let raw = begin_transaction_with_options(&preset_db, rc_options())
        .await
        .unwrap();
    let mut tx = CancellableTransaction::register(&preset_db, raw)
        .await
        .unwrap();
    assert!(tx.supports_cancel());
    assert!(!tx.can_confirm_after_cancel());
    tx.set_lock_wait_timeout(Duration::from_secs(2))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let tx_sqls = server.sqls_since(mark);
    assert!(
        tx_sqls.iter().all(|s| !s
            .to_ascii_uppercase()
            .contains("SET TRANSACTION ISOLATION LEVEL")),
        "preset pool must skip per-tx RC: {tx_sqls:?}"
    );
    assert!(
        tx_sqls
            .iter()
            .all(|s| !s.to_ascii_uppercase().contains("FAIR_LOCKING =")),
        "preset pool must skip per-tx fair_locking toggle: {tx_sqls:?}"
    );
    assert!(
        tx_sqls
            .iter()
            .any(|s| s.contains("CONNECTION_ID()") && s.contains("fair_locking")),
        "preset pool must keep per-tx registration: {tx_sqls:?}"
    );
    assert!(
        tx_sqls
            .iter()
            .any(|s| s.contains("innodb_lock_wait_timeout = 2"))
            && tx_sqls
                .iter()
                .any(|s| s.contains("innodb_lock_wait_timeout = 50")),
        "lock_wait_timeout restore must still work: {tx_sqls:?}"
    );

    let mark_rr = server.mark();
    let rr = CancellableTransaction::begin_with_options(
        &preset_db,
        TransactionOptions {
            isolation_level: Some(IsolationLevel::RepeatableRead),
            ..TransactionOptions::default()
        },
    )
    .await
    .unwrap();
    rr.rollback().await.unwrap();
    assert!(
        server
            .sqls_since(mark_rr)
            .iter()
            .any(|s| s.to_ascii_uppercase().contains("REPEATABLE READ"))
    );

    let mark_tf = server.mark();
    transaction_for(
        &preset_db,
        TransactionTimeoutOptions::new(Duration::from_secs(2))
            .with_isolation_level(IsolationLevel::ReadCommitted),
        |_| async { Ok(()) },
    )
    .await
    .unwrap();
    let tf_sqls = server.sqls_since(mark_tf);
    assert!(
        tf_sqls
            .iter()
            .all(|s| !s.to_ascii_uppercase().contains("SET TRANSACTION"))
    );
    assert!(
        tf_sqls
            .iter()
            .all(|s| !s.to_ascii_uppercase().contains("FAIR_LOCKING ="))
    );

    let plain_connect_mark = server.mark();
    let plain_db = server
        .connect_named("default_like", false, None)
        .await
        .unwrap();
    let plain_connect_sqls = server.sqls_since(plain_connect_mark);
    assert!(
        plain_connect_sqls
            .iter()
            .all(|s| !s.contains("transaction_isolation") && !s.contains("fair_locking"))
    );

    let plain_tx_mark = server.mark();
    let plain_tx = CancellableTransaction::begin_with_options(&plain_db, rc_options())
        .await
        .unwrap();
    plain_tx.commit().await.unwrap();
    let plain_sqls = server.sqls_since(plain_tx_mark);
    assert!(plain_sqls.iter().any(|s| {
        s.to_ascii_uppercase()
            .contains("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
    }));
    assert!(
        plain_sqls
            .iter()
            .any(|s| s.contains("SET SESSION tidb_pessimistic_txn_fair_locking = OFF"))
    );
    assert!(
        plain_sqls
            .iter()
            .any(|s| s.contains("SET SESSION tidb_pessimistic_txn_fair_locking = ON"))
    );

    preset_db.close().await.unwrap();
    plain_db.close().await.unwrap();
}

#[tokio::test]
async fn preset_reapplies_and_verifies_after_reconnect() {
    let server = PresetMockServer::start("8.0.11-TiDB-v8.5.8").await;
    let db = server
        .connect_named("admission", true, Some("reject"))
        .await
        .unwrap();
    let first_tx = CancellableTransaction::begin_with_options(&db, rc_options())
        .await
        .unwrap();
    first_tx.rollback().await.unwrap();
    let conns_before = server.state.accepted_conns.load(Ordering::Acquire);

    server.sever_active_connections();
    tokio::time::sleep(Duration::from_millis(40)).await;

    let reconnect_mark = server.mark();
    let second_tx = match CancellableTransaction::begin_with_options(&db, rc_options()).await {
        Ok(tx) => tx,
        Err(_) => CancellableTransaction::begin_with_options(&db, rc_options())
            .await
            .unwrap(),
    };
    second_tx.commit().await.unwrap();
    let conns_after = server.state.accepted_conns.load(Ordering::Acquire);
    assert!(
        conns_after > conns_before,
        "expected a fresh connection after sever"
    );

    let after_queries = server.queries_since(reconnect_mark);
    let latest_conn = after_queries.last().unwrap().0;
    let new_conn_sqls: Vec<&str> = after_queries
        .iter()
        .filter(|(cid, _)| *cid == latest_conn)
        .map(|(_, s)| s.as_str())
        .collect();
    assert!(new_conn_sqls.contains(&TIDB_PRESET_ISOLATION_SET_SQL));
    assert!(new_conn_sqls.contains(&TIDB_PRESET_FAIR_LOCKING_SET_SQL));
    assert!(new_conn_sqls.contains(&TIDB_PRESET_VERIFY_SQL));
    assert!(
        new_conn_sqls
            .iter()
            .all(|s| !s.to_ascii_uppercase().contains("SET TRANSACTION"))
    );
    assert_eq!(
        new_conn_sqls
            .iter()
            .filter(|s| s.contains("SET SESSION tidb_pessimistic_txn_fair_locking = OFF"))
            .count(),
        1
    );
    assert!(
        new_conn_sqls
            .iter()
            .all(|s| !s.contains("SET SESSION tidb_pessimistic_txn_fair_locking = ON"))
    );
    db.close().await.unwrap();
}

#[tokio::test]
async fn reject_policy_fails_on_initial_connect_and_reconnect_mismatch() {
    let server = PresetMockServer::start("8.0.39").await;
    let non_tidb = server
        .connect_named("admission", true, Some("reject"))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        non_tidb.contains("tidb session preset rejected"),
        "{non_tidb}"
    );

    *server.state.version.lock().unwrap() = "8.0.11-TiDB-v8.5.8".to_owned();
    server.state.reject_set_code.store(1227, Ordering::Release);
    let set_denied = server
        .connect_named("admission", true, Some("reject"))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        set_denied.contains("tidb session preset rejected"),
        "{set_denied}"
    );

    server.state.reject_set_code.store(0, Ordering::Release);
    server
        .state
        .ignore_isolation_set
        .store(true, Ordering::Release);
    let iso_mismatch = server
        .connect_named("admission", true, Some("reject"))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        iso_mismatch.contains("transaction_isolation readback mismatch"),
        "{iso_mismatch}"
    );

    server
        .state
        .ignore_isolation_set
        .store(false, Ordering::Release);
    let db = server
        .connect_named("admission", true, Some("reject"))
        .await
        .unwrap();
    server
        .state
        .ignore_fair_locking_set
        .store(true, Ordering::Release);
    server.sever_active_connections();
    tokio::time::sleep(Duration::from_millis(40)).await;

    let first_err = CancellableTransaction::begin_with_options(&db, rc_options())
        .await
        .unwrap_err();
    let reconnect_err = CancellableTransaction::begin_with_options(&db, rc_options())
        .await
        .unwrap_err();
    assert_eq!(
        reconnect_err.code(),
        Some("database_unavailable"),
        "{first_err} | {reconnect_err}"
    );
    let reject_reason = crate::seaorm::pool::dialect::lookup_tidb_preset(&db)
        .and_then(|runtime| runtime.last_reject_reason())
        .unwrap_or_default();
    assert!(
        reject_reason.contains("tidb_pessimistic_txn_fair_locking readback mismatch"),
        "{reject_reason}"
    );
    db.close().await.unwrap();
}

#[tokio::test]
async fn fallback_policy_reverts_to_per_tx_on_initial_and_reconnect_failure() {
    let server = PresetMockServer::start("8.0.11-TiDB-v8.5.8").await;
    server.state.reject_set_code.store(1227, Ordering::Release);
    let db = server
        .connect_named("admission", true, Some("fallback"))
        .await
        .unwrap();
    let mark = server.mark();
    let tx = CancellableTransaction::begin_with_options(&db, rc_options())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let sqls = server.sqls_since(mark);
    assert!(
        sqls.iter().any(|s| s
            .to_ascii_uppercase()
            .contains("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")),
        "fallback pool must send per-tx RC: {sqls:?}"
    );
    assert!(
        sqls.iter()
            .any(|s| s.contains("SET SESSION tidb_pessimistic_txn_fair_locking = OFF"))
    );
    assert!(
        sqls.iter()
            .any(|s| s.contains("SET SESSION tidb_pessimistic_txn_fair_locking = ON"))
    );
    db.close().await.unwrap();

    server.state.reject_set_code.store(0, Ordering::Release);
    let db2 = server
        .connect_named("admission", true, Some("fallback"))
        .await
        .unwrap();
    let ok_mark = server.mark();
    let ok_tx = CancellableTransaction::begin_with_options(&db2, rc_options())
        .await
        .unwrap();
    ok_tx.rollback().await.unwrap();
    assert!(
        server
            .sqls_since(ok_mark)
            .iter()
            .all(|s| !s.to_ascii_uppercase().contains("SET TRANSACTION"))
    );

    server
        .state
        .ignore_isolation_set
        .store(true, Ordering::Release);
    server
        .state
        .ignore_fair_locking_set
        .store(true, Ordering::Release);
    server.sever_active_connections();
    tokio::time::sleep(Duration::from_millis(40)).await;

    let drop_mark = server.mark();
    let tx_after_drop = match CancellableTransaction::begin_with_options(&db2, rc_options()).await {
        Ok(tx) => tx,
        Err(_) => CancellableTransaction::begin_with_options(&db2, rc_options())
            .await
            .unwrap(),
    };
    tx_after_drop.commit().await.unwrap();
    let fallback_sqls = server.sqls_since(drop_mark);
    assert!(
        fallback_sqls.iter().any(|s| s
            .to_ascii_uppercase()
            .contains("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")),
        "reconnect fallback must automatically retry with per-tx RC: {fallback_sqls:?}"
    );
    assert!(
        fallback_sqls
            .iter()
            .any(|s| s.contains("SET SESSION tidb_pessimistic_txn_fair_locking = OFF"))
    );
    assert!(
        fallback_sqls
            .iter()
            .any(|s| s.contains("SET SESSION tidb_pessimistic_txn_fair_locking = ON"))
    );
    db2.close().await.unwrap();
}

#[tokio::test]
async fn preset_degrades_to_isolation_when_fair_locking_is_restricted() {
    let server = PresetMockServer::start("8.0.11-TiDB-v8.5.8").await;
    server
        .state
        .restrict_fair_locking
        .store(1227, Ordering::Release);

    let connect_mark = server.mark();
    let db = server
        .connect_named("admission", true, Some("reject"))
        .await
        .unwrap();
    let connect_sqls = server.sqls_since(connect_mark);
    assert!(
        connect_sqls
            .iter()
            .any(|s| s == TIDB_PRESET_ISOLATION_SET_SQL)
    );
    assert!(
        connect_sqls
            .iter()
            .any(|s| s == TIDB_PRESET_FAIR_LOCKING_SET_SQL)
    );
    assert!(
        connect_sqls
            .iter()
            .any(|s| s == TIDB_PRESET_VERIFY_ISOLATION_SQL)
    );
    assert!(connect_sqls.iter().all(|s| s != TIDB_PRESET_VERIFY_SQL));
    assert_eq!(
        super::dialect::lookup_mysql(&db),
        super::dialect::MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING
    );

    let mark = server.mark();
    let raw = begin_transaction_with_options(&db, rc_options())
        .await
        .unwrap();
    let mut tx = CancellableTransaction::register(&db, raw).await.unwrap();
    assert!(tx.supports_cancel());
    tx.commit().await.unwrap();
    let tx_sqls = server.sqls_since(mark);
    assert!(
        tx_sqls
            .iter()
            .all(|s| !s.to_ascii_uppercase().contains("SET TRANSACTION")),
        "degraded preset pool must still skip per-tx RC: {tx_sqls:?}"
    );
    assert!(
        tx_sqls
            .iter()
            .all(|s| !s.to_ascii_lowercase().contains("fair_locking")),
        "degraded preset pool must not read or toggle fair_locking: {tx_sqls:?}"
    );
    db.close().await.unwrap();
}
