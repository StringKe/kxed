//! 只靠打标的来源：来源表没有游标列时，引擎不扫表，只重算同事务登记的切片；写入护栏对未打标的 UPDATE 与硬删除报 `MissingRollupMark`。

use crate::support::{
    EventRollupSlice, EventRollupSpec, ManualClock, insert_event, open_sqlite_db, read_cells,
};
use kxed_plugins::rollups::{
    DEFAULT_TABLE_PREFIX, RollupEngine, RollupError, RollupStore, Rollups, RollupsConfig,
    RollupsGuardMode, SnapshotBackend, UnmarkedSourceWriteError, UtcDay, add_duration,
    sub_duration, within_marked_tx,
};
use kxed_plugins::seaorm::sea_orm::prelude::DateTimeUtc;
use kxed_plugins::seaorm::sea_orm::{DatabaseConnection, TransactionTrait};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn marked_only_rollups(db: Arc<DatabaseConnection>, clock: ManualClock, day: UtcDay) -> Rollups {
    marked_only_rollups_with_calls(db, clock, day).0
}

fn marked_only_rollups_with_calls(
    db: Arc<DatabaseConnection>,
    clock: ManualClock,
    day: UtcDay,
) -> (Rollups, Arc<AtomicUsize>) {
    let mut config = RollupsConfig::default();
    config.write_guard_mode = RollupsGuardMode::Enforce;
    let store = RollupStore::new(db, DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock));
    let mut engine = RollupEngine::new(store, config, snapshot);
    let mut spec = EventRollupSpec::<1>::new(day);
    spec.marked_only = true;
    let calls = spec.recompute_calls.clone();
    engine.register(spec).unwrap();
    (Rollups::new(engine), calls)
}

fn slice(day: UtcDay, group: &str) -> EventRollupSlice {
    EventRollupSlice {
        project_id: 1,
        day: day.to_string(),
        group_name: Some(group.to_owned()),
    }
}

async fn commit_mark_at(
    rollups: &Rollups,
    db: &DatabaseConnection,
    clock: &ManualClock,
    created_at: DateTimeUtc,
    day: UtcDay,
    group: &str,
) {
    clock.set(created_at);
    let txn = db.begin().await.unwrap();
    rollups
        .mark_within::<EventRollupSpec<1>>(&txn, &slice(day, group))
        .await
        .unwrap();
    txn.commit().await.unwrap();
}

#[tokio::test]
async fn a_marked_only_source_recomputes_only_the_slices_marked_in_the_write_transaction() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let rollups = marked_only_rollups(db.conn.clone(), clock.clone(), day);

    insert_event(
        &db.conn,
        1,
        "a",
        day,
        add_duration(base, Duration::from_secs(10)),
        5,
    )
    .await;
    let c1 = add_duration(base, Duration::from_secs(60));
    clock.set(c1);
    let tick1 = rollups.run_tick_at(c1).await.unwrap();
    assert_eq!(tick1.total_written_rows, 0, "no cursor scan without a mark");
    assert!(read_cells(&db.conn, 1, day).await.is_empty());

    let write_at = add_duration(c1, Duration::from_secs(20));
    clock.set(write_at);
    let txn = db.conn.begin().await.unwrap();
    rollups
        .mark_within::<EventRollupSpec<1>>(&txn, &slice(day, "a"))
        .await
        .unwrap();
    txn.commit().await.unwrap();

    let c2 = add_duration(c1, Duration::from_secs(60));
    clock.set(c2);
    let tick2 = rollups.run_tick_at(c2).await.unwrap();
    assert_eq!(tick2.total_written_rows, 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&1));
}

#[tokio::test]
async fn a_mark_created_before_the_cutoff_and_committed_after_the_snapshot_is_seen_by_the_next_tick()
 {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let rollups = marked_only_rollups(db.conn.clone(), clock.clone(), day);
    insert_event(
        &db.conn,
        1,
        "a",
        day,
        add_duration(base, Duration::from_secs(10)),
        5,
    )
    .await;

    let c1 = add_duration(base, Duration::from_secs(60));
    clock.set(c1);
    let tick1 = rollups.run_tick_at(c1).await.unwrap();
    assert_eq!(tick1.total_written_rows, 0);
    assert!(read_cells(&db.conn, 1, day).await.is_empty());

    // 打标早于 c1，但在 c1 那一轮快照之后才提交，下一刻度要靠回看窗口读到它。
    commit_mark_at(
        &rollups,
        &db.conn,
        &clock,
        sub_duration(c1, Duration::from_secs(30)),
        day,
        "a",
    )
    .await;

    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    let tick2 = rollups.run_tick_at(c2).await.unwrap();
    assert_eq!(tick2.total_written_rows, 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&1));
}

#[tokio::test]
async fn marks_older_than_the_lookback_window_are_not_read() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let (rollups, calls) = marked_only_rollups_with_calls(db.conn.clone(), clock.clone(), day);
    insert_event(
        &db.conn,
        1,
        "stale",
        day,
        add_duration(base, Duration::from_secs(10)),
        5,
    )
    .await;
    let c1 = add_duration(base, Duration::from_secs(60));
    clock.set(c1);
    assert_eq!(rollups.run_tick_at(c1).await.unwrap().total_written_rows, 0);

    commit_mark_at(
        &rollups,
        &db.conn,
        &clock,
        sub_duration(c1, Duration::from_secs(300)),
        day,
        "stale",
    )
    .await;
    let calls_before = calls.load(Ordering::SeqCst);
    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    let tick2 = rollups.run_tick_at(c2).await.unwrap();
    assert_eq!(tick2.total_written_rows, 0);
    assert!(read_cells(&db.conn, 1, day).await.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), calls_before);
}

#[tokio::test]
async fn a_mark_in_the_lookback_overlap_is_recomputed_again_without_changing_cells() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let (rollups, calls) = marked_only_rollups_with_calls(db.conn.clone(), clock.clone(), day);
    insert_event(
        &db.conn,
        1,
        "a",
        day,
        add_duration(base, Duration::from_secs(10)),
        5,
    )
    .await;
    let c1 = add_duration(base, Duration::from_secs(60));
    clock.set(c1);
    assert_eq!(rollups.run_tick_at(c1).await.unwrap().total_written_rows, 0);

    commit_mark_at(
        &rollups,
        &db.conn,
        &clock,
        add_duration(c1, Duration::from_secs(290)),
        day,
        "a",
    )
    .await;
    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    let tick2 = rollups.run_tick_at(c2).await.unwrap();
    assert_eq!(tick2.total_written_rows, 1);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&1));

    let calls_after_second_tick = calls.load(Ordering::SeqCst);
    let c3 = add_duration(c1, Duration::from_secs(310));
    clock.set(c3);
    let tick3 = rollups.run_tick_at(c3).await.unwrap();
    assert!(calls.load(Ordering::SeqCst) > calls_after_second_tick);
    assert_eq!(tick3.total_written_rows, 0);
    assert_eq!(read_cells(&db.conn, 1, day).await.get("a"), Some(&1));
}

#[tokio::test]
async fn the_write_guard_requires_a_mark_for_updates_and_deletes_on_a_marked_only_source() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let rollups = marked_only_rollups(db.conn.clone(), clock, day);
    let id = insert_event(&db.conn, 1, "a", day, base, 10).await;
    let guarded = rollups.write_guard().guard_connection((*db.conn).clone());

    for sql in [
        format!("UPDATE raw_events SET amount = 20 WHERE id = {id}"),
        format!("DELETE FROM raw_events WHERE id = {id}"),
    ] {
        let error = guarded.execute_unprepared(&sql).await.unwrap_err();
        assert!(
            matches!(
                error,
                RollupError::UnmarkedSourceWrite(
                    UnmarkedSourceWriteError::MissingRollupMark { .. }
                )
            ),
            "{sql}: {error:?}"
        );
    }

    within_marked_tx(async {
        let mut tx = guarded.begin().await.unwrap();
        rollups
            .mark_within::<EventRollupSpec<1>>(tx.txn(), &slice(day, "a"))
            .await
            .unwrap();
        tx.mark_recorded("event_rollups");
        tx.execute_unprepared(&format!(
            "UPDATE raw_events SET amount = 20 WHERE id = {id}"
        ))
        .await
        .unwrap();
        tx.commit().await.unwrap();
    })
    .await;
}
