use super::*;
use crate::rollups::clock::UtcDay;

#[test]
fn tidb_as_of_and_dialect_transaction_options_match_four_backends() {
    let moment = UtcDay::from_ymd(2026, 11, 29).unwrap().start_datetime();
    assert_eq!(
        tidb_as_of_sql(moment),
        "START TRANSACTION READ ONLY AS OF TIMESTAMP '2026-11-29 00:00:00.000000'"
    );
    assert_eq!(
        tidb_session_snapshot_sql(moment),
        "SET SESSION tidb_snapshot = '2026-11-29 00:00:00.000000'"
    );
    assert_eq!(
        tidb_physical_clock_sql(),
        "SELECT CAST((@@tidb_current_ts >> 18) AS SIGNED) AS ts_ms"
    );
    assert!(mysql_physical_clock_sql().contains("UNIX_TIMESTAMP(NOW(6))"));
    let pg = transaction_options_for(SqlDialect::Postgres);
    assert_eq!(pg.isolation_level, Some(IsolationLevel::RepeatableRead));
    assert_eq!(pg.access_mode, Some(AccessMode::ReadOnly));
    for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
        let options = transaction_options_for(dialect);
        assert_eq!(options.isolation_level, None, "{dialect:?}");
        assert_eq!(options.access_mode, None, "{dialect:?}");
    }
    let sqlite = transaction_options_for(SqlDialect::Sqlite);
    assert_eq!(
        sqlite.sqlite_transaction_mode,
        Some(SqliteTransactionMode::Deferred)
    );
}

#[test]
fn physical_clock_decoder_rejects_zero_negative_and_overflow() {
    for bad in [0_i64, -1, i64::MIN, i64::MAX] {
        assert!(
            matches!(decode_tidb_clock_ms(bad), Err(RollupError::Storage(_))),
            "decode_tidb_clock_ms({bad}) 应报错"
        );
    }
    for bad in [0_i64, -100, i64::MIN, i64::MAX] {
        assert!(
            matches!(
                decode_physical_clock_micros("mysql", bad),
                Err(RollupError::Storage(_))
            ),
            "decode_physical_clock_micros({bad}) 应报错"
        );
    }
    let dt = decode_tidb_clock_ms(1_797_718_634_687).expect("合法毫秒时间戳应解码成功");
    assert_eq!(dt.unix_timestamp(), 1_797_718_634);
    assert_eq!(dt.microsecond(), 687_000);
}

/// 脏 `tidb_snapshot` 复位失败时 `finish` 与 `abort` 均拒绝静默吞错；直接丢弃脏会话时后台安全回滚且不阻塞连接池复用。
#[cfg(feature = "seaorm-sqlite")]
#[tokio::test(flavor = "multi_thread")]
async fn dirty_tidb_snapshot_session_surfaces_reset_errors_and_recovers_pool_on_drop() {
    use sea_orm::Database;
    let moment = UtcDay::from_ymd(2026, 11, 29).unwrap().start_datetime();
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let collector: Arc<dyn SnapshotUsageCollector> = Arc::new(NoopSnapshotUsageCollector);

    let clean = SnapshotSession::new(
        db.begin().await.unwrap(),
        moment,
        SqlDialect::Sqlite,
        false,
        collector.clone(),
    );
    assert!(!clean.is_tidb_snapshot_dirty());
    clean.abort().await.unwrap();

    // SQLite 不支持 `SET SESSION tidb_snapshot = ''`，恰好验证复位失败时返回错误而不是 Ok。
    let dirty_finish = SnapshotSession::new(
        db.begin().await.unwrap(),
        moment,
        SqlDialect::TiDb,
        true,
        collector.clone(),
    );
    assert!(dirty_finish.is_tidb_snapshot_dirty());
    assert!(matches!(
        dirty_finish.finish().await,
        Err(RollupError::Storage(_))
    ));

    let dirty_abort = SnapshotSession::new(
        db.begin().await.unwrap(),
        moment,
        SqlDialect::TiDb,
        true,
        collector.clone(),
    );
    assert!(matches!(
        dirty_abort.abort().await,
        Err(RollupError::Storage(_))
    ));

    // 未显式结束即丢弃脏会话时，Drop 在运行时内异步尝试清理并回滚，连接仍能正常回池复用。
    let dropped = SnapshotSession::new(
        db.begin().await.unwrap(),
        moment,
        SqlDialect::TiDb,
        true,
        collector,
    );
    drop(dropped);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, db.ping())
        .await
        .expect("pool must remain responsive after dropping a dirty snapshot session")
        .unwrap();
}

#[cfg(feature = "seaorm-mysql")]
mod tidb_real {
    use super::*;
    use crate::rollups::clock::{SystemRollupClock, elapsed_secs};
    use sea_orm::{ConnectOptions, Database};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    const DEFAULT_TIDB_URL: &str = "mysql://root@127.0.0.1:4000";
    static DB_NONCE: AtomicU64 = AtomicU64::new(0);

    fn tidb_base_url() -> String {
        std::env::var("KXED_TEST_TIDB_URL")
            .unwrap_or_else(|_| DEFAULT_TIDB_URL.to_owned())
            .trim_end_matches('/')
            .to_owned()
    }

    fn next_temp_db_name() -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = DB_NONCE.fetch_add(1, Ordering::Relaxed);
        format!(
            "test_kxed_rollup_clock_{}_{}_{}",
            std::process::id(),
            nanos,
            seq
        )
    }

    async fn with_temp_tidb<F, Fut>(f: F)
    where
        F: FnOnce(DatabaseConnection, String) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let base_url = tidb_base_url();
        let db_name = next_temp_db_name();
        let admin_conn = Database::connect(&base_url)
            .await
            .unwrap_or_else(|err| panic!("无法连接本机 TiDB ({base_url}): {err}"));

        admin_conn
            .execute_raw(Statement::from_string(
                DbBackend::MySql,
                format!("CREATE DATABASE `{db_name}`"),
            ))
            .await
            .unwrap_or_else(|err| panic!("创建临时库 `{db_name}` 失败: {err}"));

        let db_url = format!("{base_url}/{db_name}");
        let db_url_for_task = db_url.clone();
        let outcome = tokio::spawn(async move {
            let mut opts = ConnectOptions::new(db_url_for_task.clone());
            opts.max_connections(1);
            let db = Database::connect(opts)
                .await
                .unwrap_or_else(|err| panic!("连接临时库 `{db_url_for_task}` 失败: {err}"));
            f(db, db_url_for_task).await;
        })
        .await;

        let _ = admin_conn
            .execute_raw(Statement::from_string(
                DbBackend::MySql,
                format!("DROP DATABASE IF EXISTS `{db_name}`"),
            ))
            .await;

        if let Err(join_err) = outcome {
            if join_err.is_panic() {
                std::panic::resume_unwind(join_err.into_panic());
            }
            panic!("测试任务异常中止: {join_err}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "需要本机 TiDB（默认 mysql://root@127.0.0.1:4000，可通过 KXED_TEST_TIDB_URL 覆盖）"]
    async fn tidb_physical_now_reads_tso_in_transaction_and_preserves_autocommit() {
        with_temp_tidb(|db, db_url| async move {
            let backend = SnapshotBackend::new(true);
            let dialect = backend
                .detect_dialect(&db)
                .await
                .expect("detect_dialect 应成功");
            assert_eq!(dialect, SqlDialect::TiDb, "本用例须在真实 TiDB 上运行");

            // 确认 TiDB 在 autocommit 事务外查询 @@tidb_current_ts 确实返回 0。
            let outside_tx = db
                .query_one_raw(Statement::from_string(
                    DbBackend::MySql,
                    "SELECT CAST(@@tidb_current_ts AS SIGNED) AS raw_ts",
                ))
                .await
                .expect("autocommit 查询 @@tidb_current_ts 应成功")
                .expect("应返回一行");
            let raw_outside: i64 = outside_tx
                .try_get("", "raw_ts")
                .expect("解码 raw_ts 应成功");
            assert_eq!(
                raw_outside, 0,
                "TiDB autocommit 事务外 @@tidb_current_ts 应为 0"
            );

            let host_before = SystemRollupClock.now();
            let t1 = backend
                .physical_now(&db, SqlDialect::TiDb)
                .await
                .expect("第 1 次 physical_now 应成功");
            let t2 = backend
                .physical_now(&db, SqlDialect::TiDb)
                .await
                .expect("第 2 次 physical_now 应成功");
            let t3 = backend
                .physical_now(&db, SqlDialect::TiDb)
                .await
                .expect("第 3 次 physical_now 应成功");

            for (idx, ts) in [t1, t2, t3].into_iter().enumerate() {
                assert!(
                    ts.unix_timestamp() > 1_577_836_800,
                    "第 {} 次 physical_now 返回非正常时间戳: {ts}",
                    idx + 1
                );
                let drift = elapsed_secs(ts, host_before).abs();
                assert!(
                    drift <= 60,
                    "第 {} 次 physical_now ({ts}) 偏离本机 UTC ({host_before}) 超过 60s: {drift}s",
                    idx + 1
                );
            }
            assert!(
                t1 <= t2 && t2 <= t3,
                "连续 physical_now 不应倒退: {t1} -> {t2} -> {t3}"
            );

            // 验证单连接池上 autocommit 仍为 1 且事务已完整结束，普通写入对独立连接立即可见。
            let ac_row = db
                .query_one_raw(Statement::from_string(
                    DbBackend::MySql,
                    "SELECT CAST(@@autocommit AS SIGNED) AS ac",
                ))
                .await
                .expect("查询 @@autocommit 应成功")
                .expect("应返回一行");
            assert_eq!(ac_row.try_get::<i64>("", "ac").unwrap(), 1);

            db.execute_raw(Statement::from_string(
                DbBackend::MySql,
                "CREATE TABLE clock_probe (id BIGINT PRIMARY KEY, val VARCHAR(16) NOT NULL)",
            ))
            .await
            .expect("建表失败");
            db.execute_raw(Statement::from_string(
                DbBackend::MySql,
                "INSERT INTO clock_probe (id, val) VALUES (1, 'ok')",
            ))
            .await
            .expect("autocommit 插入失败");

            let observer = Database::connect(&db_url)
                .await
                .expect("独立观察连接建立失败");
            let count_row = observer
                .query_one_raw(Statement::from_string(
                    DbBackend::MySql,
                    "SELECT COUNT(*) AS cnt FROM clock_probe WHERE id = 1",
                ))
                .await
                .expect("独立连接读回失败")
                .expect("应返回一行");
            assert_eq!(count_row.try_get::<i64>("", "cnt").unwrap(), 1);

            let t4 = backend
                .physical_now(&db, SqlDialect::TiDb)
                .await
                .expect("后续 physical_now 仍应成功");
            assert!(t3 <= t4, "后续 physical_now 不应倒退: {t3} -> {t4}");
        })
        .await;
    }
}
