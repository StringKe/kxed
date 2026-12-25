//! 真实 TiDB 上用 `INFORMATION_SCHEMA.STATEMENTS_SUMMARY` 验证登记合并会话读取（2 次 SELECT 合并为 1 次）并测同连接交错 A/B 耗时。
//! 需 `KXED_TEST_SEAORM_DATABASE_URL` 指向隔离测试库（例如本机 `mysql://root:@127.0.0.1:4000/<db>`）。

use super::tx_cancel::is_tidb;
use super::{config, scalar, server_with, session};
use crate::seaorm::{CancellableTransaction, TransactionTimeoutOptions, transaction_for};
use sea_orm::sqlx::{Connection, MySqlConnection, Row};
use sea_orm::{
    ConnectionTrait, DbBackend, IsolationLevel, Statement, TransactionOptions, TransactionTrait,
};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const VERIFY_ITERS: usize = 20;
const WARMUP_ITERS: usize = 20;
const BENCH_ITERS: usize = 200;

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
        let digest: String = row.try_get(0).unwrap();
        let count: u64 = row.try_get(1).unwrap();
        map.insert(digest, count);
    }
    map
}

struct RegisterDeltas {
    combined_select: u64,
    separate_base_select: u64,
    separate_fair_select: u64,
    set_fair_off: u64,
}

fn classify_deltas(
    before: &BTreeMap<String, u64>,
    after: &BTreeMap<String, u64>,
) -> RegisterDeltas {
    let mut out = RegisterDeltas {
        combined_select: 0,
        separate_base_select: 0,
        separate_fair_select: 0,
        set_fair_off: 0,
    };
    for (digest, after_cnt) in after {
        let delta = after_cnt.saturating_sub(*before.get(digest).unwrap_or(&0));
        if delta == 0 {
            continue;
        }
        let has_conn = digest.contains("connection_id");
        let has_ver = digest.contains("@@version");
        let has_fair = digest.contains("tidb_pessimistic_txn_fair_locking");
        if digest.starts_with("select ") && has_conn && has_ver && has_fair {
            out.combined_select += delta;
        } else if digest.starts_with("select ") && has_conn && has_ver {
            out.separate_base_select += delta;
        } else if digest.starts_with("select ") && has_fair && !has_conn {
            out.separate_fair_select += delta;
        } else if digest.starts_with("set ") && has_fair && digest.contains("= off") {
            out.set_fair_off += delta;
        }
    }
    out
}

fn percentile_us(sorted: &[u128], p: usize) -> u128 {
    let idx = ((sorted.len() * p).div_ceil(100)).saturating_sub(1);
    sorted[idx.min(sorted.len() - 1)]
}

async fn legacy_two_step_register(txn: &sea_orm::DatabaseTransaction) -> bool {
    let base = Statement::from_string(
        DbBackend::MySql,
        "SELECT CAST(CONNECTION_ID() AS UNSIGNED) AS session_id, CAST(@@version AS CHAR) AS version",
    );
    let row = txn.query_one_raw(base).await.unwrap().unwrap();
    let _sid = row
        .try_get::<u64>("", "session_id")
        .or_else(|_| row.try_get::<i64>("", "session_id").map(|id| id as u64))
        .unwrap();
    let version: String = row.try_get("", "version").unwrap();
    assert!(matches!(
        kxed_core::audit::SqlDialect::from_mysql_version(&version),
        kxed_core::audit::SqlDialect::TiDb
    ));
    let fair_stmt = Statement::from_string(
        DbBackend::MySql,
        "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED) AS fair_locking",
    );
    let fair = txn
        .query_one_raw(fair_stmt)
        .await
        .unwrap()
        .unwrap()
        .try_get::<i64>("", "fair_locking")
        .unwrap();
    if fair != 0 {
        txn.execute_unprepared("SET SESSION tidb_pessimistic_txn_fair_locking = OFF")
            .await
            .unwrap();
        true
    } else {
        false
    }
}

/// 真实 TiDB 断言：已识别为 TiDB 的连接池在 `register`、`begin_on` 与 `transaction_for` 中均只发 1 次合并 SELECT，
/// 不发拆分的 `fair_locking` 查询；且保留 `fair_locking` 临时关闭/恢复与 `can_confirm_after_cancel() == false`。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB test database"]
async fn tidb_register_merges_session_reads_verified_by_statements_summary() {
    let url = server_with("mysql");
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    if !is_tidb(&mut observer).await {
        observer.close().await.unwrap();
        return;
    }
    let schema = current_schema(&mut observer).await;
    let db = config(&url, false).connect().await.unwrap();
    let initial_session = session(&db).await;
    let initial_fair = scalar(
        &db,
        "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED)",
    )
    .await;

    let opts = TransactionOptions {
        isolation_level: Some(IsolationLevel::ReadCommitted),
        ..TransactionOptions::default()
    };
    let before = summary_counts(&mut observer, &schema).await;
    for _ in 0..VERIFY_ITERS {
        let raw = db.begin_with_options(opts).await.unwrap();
        let tx = CancellableTransaction::register(&db, raw).await.unwrap();
        assert!(tx.supports_cancel());
        assert!(!tx.can_confirm_after_cancel());
        tx.rollback().await.unwrap();
    }
    for _ in 0..VERIFY_ITERS {
        transaction_for(
            &db,
            TransactionTimeoutOptions::new(Duration::from_secs(2))
                .with_isolation_level(IsolationLevel::ReadCommitted),
            |_| async { Ok(()) },
        )
        .await
        .unwrap();
    }
    let after = summary_counts(&mut observer, &schema).await;
    let deltas = classify_deltas(&before, &after);
    let expected = (VERIFY_ITERS * 2) as u64;
    assert_eq!(deltas.combined_select, expected);
    assert_eq!(deltas.separate_base_select, 0);
    assert_eq!(deltas.separate_fair_select, 0);
    if initial_fair != 0 {
        assert_eq!(deltas.set_fair_off, expected);
    }
    assert_eq!(session(&db).await, initial_session);
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED)",
        )
        .await,
        initial_fair
    );

    db.execute_unprepared("SET SESSION tidb_pessimistic_txn_fair_locking = OFF")
        .await
        .unwrap();
    let before_off = summary_counts(&mut observer, &schema).await;
    for _ in 0..VERIFY_ITERS {
        let raw = db.begin_with_options(opts).await.unwrap();
        let tx = CancellableTransaction::register(&db, raw).await.unwrap();
        assert!(!tx.can_confirm_after_cancel());
        tx.rollback().await.unwrap();
    }
    let after_off = summary_counts(&mut observer, &schema).await;
    let deltas_off = classify_deltas(&before_off, &after_off);
    assert_eq!(deltas_off.combined_select, VERIFY_ITERS as u64);
    assert_eq!(deltas_off.separate_base_select, 0);
    assert_eq!(deltas_off.separate_fair_select, 0);
    assert_eq!(deltas_off.set_fair_off, 0);

    db.close().await.unwrap();
    observer.close().await.unwrap();
}

/// 同连接交错 A/B 实测：对比旧两步 SELECT 与合并单步 SELECT 的本机 TiDB 登记耗时（P50/P99）。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB test database"]
async fn tidb_register_merged_vs_two_step_latency() {
    let url = server_with("mysql");
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    if !is_tidb(&mut observer).await {
        observer.close().await.unwrap();
        return;
    }
    let opts = TransactionOptions {
        isolation_level: Some(IsolationLevel::ReadCommitted),
        ..TransactionOptions::default()
    };

    for (label, set_off) in [
        ("fair_locking_ON_default", false),
        ("fair_locking_OFF", true),
    ] {
        let db = config(&url, false).connect().await.unwrap();
        if set_off {
            db.execute_unprepared("SET SESSION tidb_pessimistic_txn_fair_locking = OFF")
                .await
                .unwrap();
        }
        for _ in 0..WARMUP_ITERS {
            let raw = db.begin_with_options(opts).await.unwrap();
            let tx = CancellableTransaction::register(&db, raw).await.unwrap();
            tx.rollback().await.unwrap();

            let raw = db.begin_with_options(opts).await.unwrap();
            if legacy_two_step_register(&raw).await {
                raw.execute_unprepared("SET SESSION tidb_pessimistic_txn_fair_locking = ON")
                    .await
                    .unwrap();
            }
            raw.rollback().await.unwrap();
        }

        let mut merged_us = Vec::with_capacity(BENCH_ITERS);
        let mut legacy_us = Vec::with_capacity(BENCH_ITERS);
        for i in 0..BENCH_ITERS {
            let run_merged = || async {
                let raw = db.begin_with_options(opts).await.unwrap();
                let started = Instant::now();
                let tx = CancellableTransaction::register(&db, raw).await.unwrap();
                let elapsed = started.elapsed().as_micros();
                tx.rollback().await.unwrap();
                elapsed
            };
            let run_legacy = || async {
                let raw = db.begin_with_options(opts).await.unwrap();
                let started = Instant::now();
                let changed = legacy_two_step_register(&raw).await;
                let elapsed = started.elapsed().as_micros();
                if changed {
                    raw.execute_unprepared("SET SESSION tidb_pessimistic_txn_fair_locking = ON")
                        .await
                        .unwrap();
                }
                raw.rollback().await.unwrap();
                elapsed
            };
            if i % 2 == 0 {
                merged_us.push(run_merged().await);
                legacy_us.push(run_legacy().await);
            } else {
                legacy_us.push(run_legacy().await);
                merged_us.push(run_merged().await);
            }
        }

        merged_us.sort_unstable();
        legacy_us.sort_unstable();
        let mean = |xs: &[u128]| xs.iter().sum::<u128>() / (xs.len() as u128);
        eprintln!(
            "[{label}] legacy(2-SELECT) n={BENCH_ITERS} min={}us P50={}us P95={}us P99={}us mean={}us",
            legacy_us[0],
            percentile_us(&legacy_us, 50),
            percentile_us(&legacy_us, 95),
            percentile_us(&legacy_us, 99),
            mean(&legacy_us),
        );
        eprintln!(
            "[{label}] merged(1-SELECT) n={BENCH_ITERS} min={}us P50={}us P95={}us P99={}us mean={}us",
            merged_us[0],
            percentile_us(&merged_us, 50),
            percentile_us(&merged_us, 95),
            percentile_us(&merged_us, 99),
            mean(&merged_us),
        );
        db.close().await.unwrap();
    }
    observer.close().await.unwrap();
}
