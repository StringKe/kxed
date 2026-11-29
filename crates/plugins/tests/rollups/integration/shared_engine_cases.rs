//! 完整复刻共享引擎语义规范 `spec/engine-cases.json` 全部 5 组用例：水位线、回看、改组、零差异跳过、升版本回填与旧进程拒绝、每晚重扫纠偏。

use crate::support::{
    corrupt_cell, insert_event, open_sqlite_db, raw_event, read_cells, EventRollupSlice,
    EventRollupSpec, ManualClock,
};
use kxed_plugins::rollups::{
    add_duration, RollupEngine, RollupStore, Rollups, RollupsConfig, SnapshotBackend, UtcDay,
    DEFAULT_TABLE_PREFIX,
};
use kxed_plugins::seaorm::sea_orm::{ActiveModelTrait, EntityTrait, Set, TransactionTrait};
use std::sync::Arc;
use std::time::Duration;

fn build_engine<const V: i32>(
    db: Arc<kxed_plugins::seaorm::sea_orm::DatabaseConnection>,
    clock: ManualClock,
    day: UtcDay,
    config: RollupsConfig,
) -> Rollups {
    let store = RollupStore::new(db, DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock));
    let mut engine = RollupEngine::new(store, config, snapshot);
    engine.register(EventRollupSpec::<V>::new(day)).unwrap();
    Rollups::new(engine)
}

#[tokio::test]
async fn rows_after_cutoff_wait_for_next_tick_and_unchanged_ticks_write_zero_rows() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let rollups = build_engine::<1>(
        db.conn.clone(),
        clock.clone(),
        day,
        RollupsConfig::default(),
    );

    let t1 = add_duration(base, Duration::from_secs(10));
    let t2 = add_duration(base, Duration::from_secs(20));
    insert_event(&db.conn, 1, "a", day, t1, 1).await;
    insert_event(&db.conn, 1, "a", day, t2, 1).await;

    let cutoff1 = add_duration(base, Duration::from_secs(60));
    let t3 = add_duration(cutoff1, Duration::from_secs(30));
    insert_event(&db.conn, 1, "a", day, t3, 1).await;

    clock.set(add_duration(cutoff1, Duration::from_secs(15)));
    let tick1 = rollups.run_tick_at(cutoff1).await.unwrap();
    assert_eq!(tick1.total_written_rows, 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&2));

    let cutoff2 = add_duration(cutoff1, Duration::from_secs(300));
    clock.set(add_duration(cutoff2, Duration::from_secs(15)));
    let tick2 = rollups.run_tick_at(cutoff2).await.unwrap();
    assert_eq!(tick2.total_written_rows, 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&3));

    let cutoff3 = add_duration(cutoff2, Duration::from_secs(300));
    clock.set(add_duration(cutoff3, Duration::from_secs(15)));
    let tick3 = rollups.run_tick_at(cutoff3).await.unwrap();
    assert_eq!(tick3.total_written_rows, 0);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&3));
}

#[tokio::test]
async fn moving_a_source_row_between_groups_zeros_old_cell_and_increments_new_cell() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let rollups = build_engine::<1>(
        db.conn.clone(),
        clock.clone(),
        day,
        RollupsConfig::default(),
    );

    let r1 = insert_event(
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
    let tick1 = rollups.run_tick_at(c1).await.unwrap();
    assert_eq!(tick1.total_written_rows, 1);
    let cells = read_cells(&db.conn, 1, day).await;
    assert_eq!(cells.get("a"), Some(&1));
    assert_eq!(cells.get("b"), None);

    let move_at = add_duration(c1, Duration::from_secs(20));
    clock.set(move_at);
    let txn = db.conn.begin().await.unwrap();
    rollups
        .mark_within::<EventRollupSpec<1>>(
            &txn,
            &EventRollupSlice {
                project_id: 1,
                day: day.to_string(),
                group_name: Some("a".to_owned()),
            },
        )
        .await
        .unwrap();
    let mut active: raw_event::ActiveModel = raw_event::Entity::find_by_id(r1)
        .one(&txn)
        .await
        .unwrap()
        .unwrap()
        .into();
    active.group_name = Set("b".to_owned());
    active.updated_at = Set(move_at);
    active.update(&txn).await.unwrap();
    txn.commit().await.unwrap();

    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    let tick2 = rollups.run_tick_at(c2).await.unwrap();
    assert_eq!(tick2.total_written_rows, 2);
    let cells = read_cells(&db.conn, 1, day).await;
    assert_eq!(cells.get("a"), Some(&0));
    assert_eq!(cells.get("b"), Some(&1));
}

#[tokio::test]
async fn swapping_two_rows_with_identical_totals_writes_zero_changed_cells() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let rollups = build_engine::<1>(
        db.conn.clone(),
        clock.clone(),
        day,
        RollupsConfig::default(),
    );

    let r1 = insert_event(
        &db.conn,
        1,
        "a",
        day,
        add_duration(base, Duration::from_secs(10)),
        1,
    )
    .await;
    let r2 = insert_event(
        &db.conn,
        1,
        "b",
        day,
        add_duration(base, Duration::from_secs(20)),
        1,
    )
    .await;
    let c1 = add_duration(base, Duration::from_secs(60));
    clock.set(c1);
    let tick1 = rollups.run_tick_at(c1).await.unwrap();
    assert_eq!(tick1.total_written_rows, 2);

    let swap_at = add_duration(c1, Duration::from_secs(30));
    clock.set(swap_at);
    for (id, next_group) in [(r1, "b"), (r2, "a")] {
        let mut active: raw_event::ActiveModel = raw_event::Entity::find_by_id(id)
            .one(&*db.conn)
            .await
            .unwrap()
            .unwrap()
            .into();
        active.group_name = Set(next_group.to_owned());
        active.updated_at = Set(swap_at);
        active.update(&*db.conn).await.unwrap();
    }

    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    let tick2 = rollups.run_tick_at(c2).await.unwrap();
    assert_eq!(tick2.total_written_rows, 0);
    let cells = read_cells(&db.conn, 1, day).await;
    assert_eq!(cells.get("a"), Some(&1));
    assert_eq!(cells.get("b"), Some(&1));
}

#[tokio::test]
async fn version_upgrade_triggers_full_rebuild_and_older_code_process_refuses_to_publish() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);

    let v1 = build_engine::<1>(
        db.conn.clone(),
        clock.clone(),
        day,
        RollupsConfig::default(),
    );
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
    assert_eq!(v1.run_tick_at(c1).await.unwrap().total_written_rows, 1);

    let v2 = build_engine::<2>(
        db.conn.clone(),
        clock.clone(),
        day,
        RollupsConfig::default(),
    );
    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    let upgraded = v2.run_tick_at(c2).await.unwrap();
    assert!(!upgraded.stale_code_version);

    corrupt_cell(&db.conn, 1, day, "a", 42).await;
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&42));

    let work = v2.run_work(None).await.unwrap();
    assert!(work.processed_days >= 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&1));

    let c3 = add_duration(c2, Duration::from_secs(300));
    clock.set(c3);
    let stale = v1.run_tick_at(c3).await.unwrap();
    assert!(stale.stale_code_version);
    assert!(stale.published_at.is_none());
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&1));
}

#[tokio::test]
async fn nightly_rescan_corrects_drift_and_records_drifted_cells() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let mut cfg = RollupsConfig::default();
    cfg.rescan_hour = 3;
    cfg.rescan_days = 9;
    let rollups = build_engine::<1>(db.conn.clone(), clock.clone(), day, cfg);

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
    assert_eq!(rollups.run_tick_at(c1).await.unwrap().total_written_rows, 1);

    corrupt_cell(&db.conn, 1, day, "a", 42).await;
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&42));

    let rescan_time = add_duration(day.start_datetime(), Duration::from_secs(4 * 3_600));
    clock.set(rescan_time);
    let work = rollups.run_work(None).await.unwrap();
    assert_eq!(work.drifted_cells, 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&1));
}
