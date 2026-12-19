//! 只靠打标的来源：来源表没有游标列时，引擎不扫表，只重算同事务登记的切片；写入护栏对未打标的 UPDATE 与硬删除报 `MissingRollupMark`。

use crate::support::{
    insert_event, open_sqlite_db, read_cells, EventRollupSlice, EventRollupSpec, ManualClock,
};
use kxed_plugins::rollups::{
    add_duration, within_marked_tx, RollupEngine, RollupError, RollupStore, Rollups, RollupsConfig,
    RollupsGuardMode, SnapshotBackend, UnmarkedSourceWriteError, UtcDay, DEFAULT_TABLE_PREFIX,
};
use kxed_plugins::seaorm::sea_orm::TransactionTrait;
use std::sync::Arc;
use std::time::Duration;

fn marked_only_rollups(
    db: Arc<kxed_plugins::seaorm::sea_orm::DatabaseConnection>,
    clock: ManualClock,
    day: UtcDay,
) -> Rollups {
    let mut config = RollupsConfig::default();
    config.write_guard_mode = RollupsGuardMode::Enforce;
    let store = RollupStore::new(db, DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock));
    let mut engine = RollupEngine::new(store, config, snapshot);
    let mut spec = EventRollupSpec::<1>::new(day);
    spec.marked_only = true;
    engine.register(spec).unwrap();
    Rollups::new(engine)
}

fn slice(day: UtcDay, group: &str) -> EventRollupSlice {
    EventRollupSlice {
        project_id: 1,
        day: day.to_string(),
        group_name: Some(group.to_owned()),
    }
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
