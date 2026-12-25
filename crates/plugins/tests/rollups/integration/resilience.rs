//! 引擎抗压与高可用机制测试：延迟成熟、多事务分批提交、内存二分拆批与单片跳过、3 次连崩熔断 24h 与恢复、`schema_changed_at`、`rebuild_after`、`DoneDays` 跳过与 `refresh_rollup` 助手。

use crate::support::{
    EventRollupSlice, EventRollupSpec, ManualClock, corrupt_cell, insert_event, open_sqlite_db,
    read_cells,
};
use kxed_plugins::rollups::{
    DEFAULT_TABLE_PREFIX, RollupEngine, RollupStore, Rollups, RollupsConfig, SnapshotBackend,
    UtcDay, add_duration, refresh_rollup_day,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn delayed_by_source_matures_rows_after_the_configured_delay() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let t0 = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(t0);

    let mut spec = EventRollupSpec::<1>::new(day);
    spec.delayed_by = Duration::from_secs(600);
    let store = RollupStore::new(db.conn.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock.clone()));
    let mut engine = RollupEngine::new(store, RollupsConfig::default(), snapshot);
    engine.register(spec).unwrap();
    let rollups = Rollups::new(engine);

    insert_event(
        &db.conn,
        1,
        "mature",
        day,
        add_duration(t0, Duration::from_secs(10)),
        5,
    )
    .await;

    let c1 = add_duration(t0, Duration::from_secs(300));
    clock.set(c1);
    let tick1 = rollups.run_tick_at(c1).await.unwrap();
    assert_eq!(tick1.total_written_rows, 0);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("mature"), None);

    let c2 = add_duration(t0, Duration::from_secs(900));
    clock.set(c2);
    let tick2 = rollups.run_tick_at(c2).await.unwrap();
    assert_eq!(tick2.total_written_rows, 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("mature"), Some(&1));
}

#[tokio::test]
async fn writes_exceeding_max_rows_per_tx_commit_in_batches_and_advance_cutoff_last() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let mut cfg = RollupsConfig::default();
    cfg.max_rows_per_tx = 2;

    let store = RollupStore::new(db.conn.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock.clone()));
    let mut engine = RollupEngine::new(store, cfg, snapshot);
    engine.register(EventRollupSpec::<1>::new(day)).unwrap();
    let rollups = Rollups::new(engine);

    for idx in 0..5 {
        insert_event(
            &db.conn,
            1,
            &format!("g{idx}"),
            day,
            add_duration(base, Duration::from_secs(10 + idx)),
            1,
        )
        .await;
    }

    let c1 = add_duration(base, Duration::from_secs(60));
    clock.set(c1);
    let report = rollups.run_tick_at(c1).await.unwrap();
    assert_eq!(report.total_written_rows, 5);
    assert_eq!(report.write_transactions, 3);
    assert_eq!(report.published_at, Some(c1));
    assert_eq!(read_cells(&db.conn, 1, day).await.len(), 5);
}

#[tokio::test]
async fn memory_limit_splits_slice_batches_and_skips_oversized_single_slices() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);

    for idx in 0..4 {
        insert_event(
            &db.conn,
            1,
            &format!("group_{idx}"),
            day,
            add_duration(base, Duration::from_secs(10 + idx)),
            1,
        )
        .await;
    }

    let mut cfg = RollupsConfig::default();
    cfg.max_recompute_bytes = 900;
    let store = RollupStore::new(db.conn.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock.clone()));
    let mut engine = RollupEngine::new(store.clone(), cfg, snapshot);
    engine.register(EventRollupSpec::<1>::new(day)).unwrap();
    let rollups = Rollups::new(engine);

    let c1 = add_duration(base, Duration::from_secs(60));
    clock.set(c1);
    let split_report = rollups.run_tick_at(c1).await.unwrap();
    assert!(split_report.split_batches >= 1);
    assert_eq!(split_report.skipped_oversize_slices, 0);
    assert_eq!(split_report.total_written_rows, 4);

    let huge_group = "x".repeat(2_000);
    insert_event(
        &db.conn,
        1,
        &huge_group,
        day,
        add_duration(c1, Duration::from_secs(20)),
        1,
    )
    .await;
    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    let skip_report = rollups.run_tick_at(c2).await.unwrap();
    assert_eq!(skip_report.skipped_oversize_slices, 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get(&huge_group), None);
}

#[tokio::test]
async fn three_consecutive_day_crashes_pause_the_day_for_24h_until_reset_or_expiry() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let mut cfg = RollupsConfig::default();
    cfg.rebuild_delay = Duration::ZERO;
    cfg.crash_limit = 3;
    cfg.crash_pause_duration = Duration::from_secs(24 * 3_600);

    let spec = EventRollupSpec::<1>::new(day);
    let fail_flag = spec.fail_recompute.clone();
    let store = RollupStore::new(db.conn.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock.clone()));
    let mut engine = RollupEngine::new(store, cfg, snapshot);
    engine.register(spec).unwrap();
    let rollups = Rollups::new(engine);

    insert_event(
        &db.conn,
        1,
        "a",
        day,
        add_duration(base, Duration::from_secs(10)),
        1,
    )
    .await;
    let c1 = add_duration(base, Duration::from_secs(60));
    clock.set(c1);
    rollups.run_tick_at(c1).await.unwrap();
    corrupt_cell(&db.conn, 1, day, "a", 99).await;
    rollups
        .schedule_rebuild("event_rollups", day, day)
        .await
        .unwrap();

    fail_flag.store(true, Ordering::SeqCst);
    for expected in 1..=3 {
        assert!(rollups.run_work(Some(1)).await.is_err());
        let status = rollups.status().await.unwrap();
        assert_eq!(status.tables[0].crash_count, expected);
    }
    let status = rollups.status().await.unwrap();
    assert!(status.tables[0].paused_until.is_some());

    fail_flag.store(false, Ordering::SeqCst);
    let paused_work = rollups.run_work(None).await.unwrap();
    assert_eq!(paused_work.processed_days, 0);
    assert_eq!(paused_work.paused_days, 1);

    assert!(
        rollups
            .reset_crash("event_rollups", Some(day))
            .await
            .unwrap()
    );
    let resumed = rollups.run_work(None).await.unwrap();
    assert_eq!(resumed.processed_days, 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&1));
}

#[tokio::test]
async fn schema_changed_at_skips_stale_ticks_and_pauses_work_until_cutoff_advances() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let mut cfg = RollupsConfig::default();
    cfg.rebuild_delay = Duration::ZERO;

    let store = RollupStore::new(db.conn.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock.clone()));
    let mut engine = RollupEngine::new(store, cfg, snapshot);
    engine.register(EventRollupSpec::<1>::new(day)).unwrap();
    let rollups = Rollups::new(engine);

    let c1 = add_duration(base, Duration::from_secs(300));
    clock.set(c1);
    rollups.run_tick_at(c1).await.unwrap();

    let migration_at = add_duration(c1, Duration::from_secs(120));
    clock.set(migration_at);
    rollups.record_schema_changed().await.unwrap();

    let stale_work = rollups.run_work(None).await.unwrap();
    assert!(stale_work.skipped_stale_schema);

    let tick = rollups.run_tick_at(c1).await.unwrap();
    assert!(tick.skipped_ticks);
    assert!(tick.published_at.unwrap() > migration_at);
}

#[tokio::test]
async fn rebuild_after_holds_rebuilds_and_ticks_skip_rebuilding_days_unless_marked_done() {
    let db = open_sqlite_db().await;
    let day1 = UtcDay::from_ymd(2026, 11, 28).unwrap();
    let day2 = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day2.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let mut cfg = RollupsConfig::default();
    cfg.rebuild_delay = Duration::from_secs(600);

    let spec = EventRollupSpec::<1>::new(day1);
    let store = RollupStore::new(db.conn.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock.clone()));
    let mut engine = RollupEngine::new(store.clone(), cfg, snapshot);
    engine.register(spec.clone()).unwrap();
    let rollups = Rollups::new(engine);

    let c1 = add_duration(base, Duration::from_secs(60));
    clock.set(c1);
    rollups.run_tick_at(c1).await.unwrap();
    rollups
        .schedule_rebuild("event_rollups", day1, day2)
        .await
        .unwrap();

    let held = rollups.run_work(None).await.unwrap();
    assert_eq!(held.processed_days, 0);
    assert_eq!(held.waiting_rebuild_after, 1);

    insert_event(
        &db.conn,
        1,
        "hist",
        day1,
        add_duration(c1, Duration::from_secs(30)),
        1,
    )
    .await;
    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    let tick_skipped = rollups.run_tick_at(c2).await.unwrap();
    assert_eq!(tick_skipped.recomputed_slices, 0);

    store.done_days().mark_done("event_rollups", day1).await;
    insert_event(
        &db.conn,
        1,
        "hist",
        day1,
        add_duration(c2, Duration::from_secs(30)),
        1,
    )
    .await;
    let c3 = add_duration(c2, Duration::from_secs(300));
    clock.set(c3);
    let tick_after_done = rollups.run_tick_at(c3).await.unwrap();
    assert!(tick_after_done.recomputed_slices >= 1);

    let refreshed_rows = refresh_rollup_day(
        &spec,
        &store,
        day1,
        add_duration(c3, Duration::from_secs(60)),
    )
    .await
    .unwrap();
    assert_eq!(refreshed_rows, 0);
    assert_eq!(read_cells(&db.conn, 1, day1).await.get("hist"), Some(&2));

    let slice = EventRollupSlice {
        project_id: 1,
        day: day1.to_string(),
        group_name: Some("hist".to_owned()),
    };
    let check = rollups
        .check_slice_json("event_rollups", &serde_json::to_string(&slice).unwrap())
        .await
        .unwrap();
    assert!(check.is_clean());
}
