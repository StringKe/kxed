//! 真实 TiDB 8.5.8 集成验证与 3×600 笔空事务同口径对照（P50/P99）。
//! 需 `KXED_TEST_SEAORM_DATABASE_URL` 指向隔离 TiDB 测试库。

use super::tx_cancel::is_tidb;
use super::{scalar, server_with, session};
use crate::seaorm::{
    CancellableTransaction, DatabaseConfig, RollbackConfirmation, begin_transaction_with_options,
};
use kxed_core::ConfigLoader;
use sea_orm::sqlx::{Connection, MySqlConnection, Row};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, IsolationLevel, Statement, TransactionOptions,
};
use std::collections::BTreeMap;
use std::time::Instant;

const VERIFY_ITERS: usize = 20;
const ROUNDS: usize = 3;
const WARMUP_PER_ROUND: usize = 30;
const TX_PER_ROUND: usize = 600;

fn named_pool_config(url: &str, name: &str, preset: bool, on_failure: &str) -> DatabaseConfig {
    let url_key = format!("database.connections.{name}.url");
    let max_key = format!("database.connections.{name}.max_connections");
    let min_key = format!("database.connections.{name}.min_connections");
    let enabled_key = format!("database.connections.{name}.tidb_session_preset.enabled");
    let failure_key = format!("database.connections.{name}.tidb_session_preset.on_failure");
    let mut loader = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .with_override("database.max_connections", 2)
        .unwrap()
        .with_override("database.min_connections", 1)
        .unwrap()
        .with_override("database.release_ping_timeout", "10s")
        .unwrap()
        .with_override(&url_key, url)
        .unwrap()
        .with_override(&max_key, 1)
        .unwrap()
        .with_override(&min_key, 1)
        .unwrap();
    if preset {
        loader = loader
            .with_override(&enabled_key, true)
            .unwrap()
            .with_override(&failure_key, on_failure)
            .unwrap();
    }
    loader
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .unwrap()
        .connection(name)
        .unwrap()
}

fn rc_options() -> TransactionOptions {
    TransactionOptions {
        isolation_level: Some(IsolationLevel::ReadCommitted),
        ..TransactionOptions::default()
    }
}

async fn session_vars(db: &DatabaseConnection) -> (String, i64) {
    let stmt = Statement::from_string(
        DbBackend::MySql,
        "SELECT CAST(@@SESSION.transaction_isolation AS CHAR) AS iso, \
         CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED) AS fl",
    );
    let row = db.query_one_raw(stmt).await.unwrap().unwrap();
    let iso: String = row.try_get("", "iso").unwrap();
    let fl: i64 = row.try_get("", "fl").unwrap();
    (iso, fl)
}

async fn global_vars(observer: &mut MySqlConnection) -> (String, i64) {
    let row = sea_orm::sqlx::query(
        "SELECT CAST(@@GLOBAL.transaction_isolation AS CHAR), \
         CAST(@@GLOBAL.tidb_pessimistic_txn_fair_locking AS SIGNED)",
    )
    .fetch_one(observer)
    .await
    .unwrap();
    (
        row.try_get::<String, _>(0).unwrap(),
        row.try_get::<i64, _>(1).unwrap(),
    )
}

async fn current_schema(observer: &mut MySqlConnection) -> String {
    sea_orm::sqlx::query("SELECT DATABASE()")
        .fetch_one(observer)
        .await
        .unwrap()
        .try_get::<String, _>(0)
        .unwrap()
}

async fn summary_counts(observer: &mut MySqlConnection, schema: &str) -> BTreeMap<String, u64> {
    let rows = sea_orm::sqlx::query(
        "SELECT LOWER(DIGEST_TEXT) AS digest, CAST(SUM(EXEC_COUNT) AS UNSIGNED) AS cnt \
         FROM INFORMATION_SCHEMA.STATEMENTS_SUMMARY \
         WHERE SCHEMA_NAME = ? \
           AND (LOWER(DIGEST_TEXT) LIKE '%connection_id%' \
                OR LOWER(DIGEST_TEXT) LIKE '%tidb_pessimistic_txn_fair_locking%') \
         GROUP BY LOWER(DIGEST_TEXT)",
    )
    .bind(schema)
    .fetch_all(observer)
    .await
    .unwrap();
    let mut map = BTreeMap::new();
    for row in rows {
        map.insert(
            row.try_get::<String, _>(0).unwrap(),
            row.try_get::<u64, _>(1).unwrap(),
        );
    }
    map
}

fn delta_counts(before: &BTreeMap<String, u64>, after: &BTreeMap<String, u64>) -> (u64, u64) {
    let (mut combined_select, mut set_fair_off) = (0, 0);
    for (digest, after_cnt) in after {
        let delta = after_cnt.saturating_sub(*before.get(digest).unwrap_or(&0));
        if delta == 0 {
            continue;
        }
        let has_conn = digest.contains("connection_id");
        let has_ver = digest.contains("@@version");
        let has_fair = digest.contains("tidb_pessimistic_txn_fair_locking");
        if digest.starts_with("select ") && has_conn && has_ver && has_fair {
            combined_select += delta;
        } else if digest.starts_with("set ")
            && has_fair
            && !digest.contains("transaction_isolation")
            && digest.contains("= off")
        {
            set_fair_off += delta;
        }
    }
    (combined_select, set_fair_off)
}

fn percentile_us(sorted: &[u128], p: usize) -> u128 {
    let idx = ((sorted.len() * p).div_ceil(100)).saturating_sub(1);
    sorted[idx.min(sorted.len() - 1)]
}

/// 真实 TiDB 合同：预设只作用于启用的命名连接池、不改全局设置、重连与取消隔离后自动重新预设并校验。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB test database"]
async fn tidb_named_pool_session_preset_contract_and_reconnect() {
    let url = server_with("mysql");
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    if !is_tidb(&mut observer).await {
        observer.close().await.unwrap();
        return;
    }
    let schema = current_schema(&mut observer).await;
    let globals_before = global_vars(&mut observer).await;

    let preset_db = named_pool_config(&url, "admission", true, "reject")
        .connect()
        .await
        .unwrap();
    let plain_db = named_pool_config(&url, "plain", false, "reject")
        .connect()
        .await
        .unwrap();

    assert_eq!(
        session_vars(&preset_db).await,
        ("READ-COMMITTED".to_owned(), 0)
    );
    assert_eq!(session_vars(&plain_db).await, globals_before);

    let before_preset = summary_counts(&mut observer, &schema).await;
    for _ in 0..VERIFY_ITERS {
        let raw = begin_transaction_with_options(&preset_db, rc_options())
            .await
            .unwrap();
        let tx = CancellableTransaction::register(&preset_db, raw)
            .await
            .unwrap();
        assert!(tx.supports_cancel());
        assert!(!tx.can_confirm_after_cancel());
        tx.rollback().await.unwrap();
    }
    let after_preset = summary_counts(&mut observer, &schema).await;
    let (preset_combined, preset_set_off) = delta_counts(&before_preset, &after_preset);
    assert_eq!(preset_combined, VERIFY_ITERS as u64);
    assert_eq!(preset_set_off, 0);

    let before_plain = summary_counts(&mut observer, &schema).await;
    for _ in 0..VERIFY_ITERS {
        let raw = begin_transaction_with_options(&plain_db, rc_options())
            .await
            .unwrap();
        let tx = CancellableTransaction::register(&plain_db, raw)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
    }
    let after_plain = summary_counts(&mut observer, &schema).await;
    let (plain_combined, plain_set_off) = delta_counts(&before_plain, &after_plain);
    assert_eq!(plain_combined, VERIFY_ITERS as u64);
    if globals_before.1 != 0 {
        assert_eq!(plain_set_off, VERIFY_ITERS as u64);
    }

    let first_sid = session(&preset_db).await;
    let kill_sql = format!("KILL {first_sid}");
    let _ = sea_orm::sqlx::raw_sql(sea_orm::sqlx::AssertSqlSafe(kill_sql))
        .execute(&mut observer)
        .await;
    let mut new_sid = first_sid;
    for _ in 0..10 {
        if let Ok(Some(row)) = preset_db
            .query_one_raw(Statement::from_string(
                DbBackend::MySql,
                "SELECT CAST(CONNECTION_ID() AS SIGNED)",
            ))
            .await
        {
            let sid = row.try_get_by_index::<i64>(0).unwrap();
            if sid != first_sid {
                new_sid = sid;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_ne!(new_sid, first_sid, "expected reconnect to new TiDB session");
    assert_eq!(
        session_vars(&preset_db).await,
        ("READ-COMMITTED".to_owned(), 0)
    );

    let cancel_tx = CancellableTransaction::begin_with_options(&preset_db, rc_options())
        .await
        .unwrap();
    let confirmation = cancel_tx.cancel_and_rollback().await;
    assert!(
        matches!(confirmation, RollbackConfirmation::Isolated { .. }),
        "TiDB cancel must still isolate, got {confirmation:?}"
    );
    assert_eq!(
        scalar(&preset_db, "SELECT 1").await,
        1,
        "pool must recover after cancel isolation"
    );
    assert_eq!(
        session_vars(&preset_db).await,
        ("READ-COMMITTED".to_owned(), 0)
    );
    assert_eq!(
        global_vars(&mut observer).await,
        globals_before,
        "global variables must never be modified"
    );

    preset_db.close().await.unwrap();
    plain_db.close().await.unwrap();
    observer.close().await.unwrap();
}

async fn run_empty_tx(db: &DatabaseConnection, opts: TransactionOptions) -> u128 {
    let started = Instant::now();
    let raw = begin_transaction_with_options(db, opts).await.unwrap();
    let tx = CancellableTransaction::register(db, raw).await.unwrap();
    tx.rollback().await.unwrap();
    started.elapsed().as_micros()
}

/// 真实 TiDB 8.5.8 上 3×600 笔空事务同口径对照：逐笔 RC + fair_locking ON->OFF->ON vs 专用命名连接池会话预设。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB test database"]
async fn tidb_session_preset_3x600_empty_tx_latency_comparison() {
    let url = server_with("mysql");
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    if !is_tidb(&mut observer).await {
        observer.close().await.unwrap();
        return;
    }
    let globals_before = global_vars(&mut observer).await;
    let plain_db = named_pool_config(&url, "plain", false, "reject")
        .connect()
        .await
        .unwrap();
    let preset_db = named_pool_config(&url, "admission", true, "reject")
        .connect()
        .await
        .unwrap();
    let opts = rc_options();

    let mut all_plain = Vec::with_capacity(ROUNDS * TX_PER_ROUND);
    let mut all_preset = Vec::with_capacity(ROUNDS * TX_PER_ROUND);

    for round in 1..=ROUNDS {
        for _ in 0..WARMUP_PER_ROUND {
            let raw = begin_transaction_with_options(&plain_db, opts)
                .await
                .unwrap();
            CancellableTransaction::register(&plain_db, raw)
                .await
                .unwrap()
                .rollback()
                .await
                .unwrap();
            let raw = begin_transaction_with_options(&preset_db, opts)
                .await
                .unwrap();
            CancellableTransaction::register(&preset_db, raw)
                .await
                .unwrap()
                .rollback()
                .await
                .unwrap();
        }

        let mut round_plain = Vec::with_capacity(TX_PER_ROUND);
        let mut round_preset = Vec::with_capacity(TX_PER_ROUND);
        for i in 0..TX_PER_ROUND {
            if i % 2 == 0 {
                round_plain.push(run_empty_tx(&plain_db, opts).await);
                round_preset.push(run_empty_tx(&preset_db, opts).await);
            } else {
                round_preset.push(run_empty_tx(&preset_db, opts).await);
                round_plain.push(run_empty_tx(&plain_db, opts).await);
            }
        }
        all_plain.extend_from_slice(&round_plain);
        all_preset.extend_from_slice(&round_preset);
        round_plain.sort_unstable();
        round_preset.sort_unstable();
        eprintln!(
            "[round {round}/{ROUNDS}] plain(per-tx) P50={}us P99={}us | preset(named-pool) P50={}us P99={}us",
            percentile_us(&round_plain, 50),
            percentile_us(&round_plain, 99),
            percentile_us(&round_preset, 50),
            percentile_us(&round_preset, 99),
        );
    }

    all_plain.sort_unstable();
    all_preset.sort_unstable();
    let mean = |xs: &[u128]| xs.iter().sum::<u128>() / (xs.len() as u128);
    let total = ROUNDS * TX_PER_ROUND;
    eprintln!(
        "[total 3x600={total}] plain(per-tx RC + fair_locking ON->OFF->ON) min={}us P50={}us P95={}us P99={}us mean={}us",
        all_plain[0],
        percentile_us(&all_plain, 50),
        percentile_us(&all_plain, 95),
        percentile_us(&all_plain, 99),
        mean(&all_plain),
    );
    eprintln!(
        "[total 3x600={total}] preset(TiDB named pool preset)               min={}us P50={}us P95={}us P99={}us mean={}us",
        all_preset[0],
        percentile_us(&all_preset, 50),
        percentile_us(&all_preset, 95),
        percentile_us(&all_preset, 99),
        mean(&all_preset),
    );

    assert_eq!(global_vars(&mut observer).await, globals_before);
    assert!(
        percentile_us(&all_preset, 50) < percentile_us(&all_plain, 50),
        "preset pool P50 should beat per-tx baseline"
    );

    preset_db.close().await.unwrap();
    plain_db.close().await.unwrap();
    observer.close().await.unwrap();
}
