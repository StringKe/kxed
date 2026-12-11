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
        "SELECT (@@tidb_current_ts >> 18) AS ts_ms"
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

    // SQLite 不支持 `SET SESSION tidb_snapshot = ''`，恰好验证复位失败时不再静默返回 Ok。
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
