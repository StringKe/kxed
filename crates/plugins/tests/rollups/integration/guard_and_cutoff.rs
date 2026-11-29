//! `WriteGuard` 写入护栏（未刷游标、未打标修改落桶列/硬删除、`untracked`、迁移期豁免、白名单列）与 `ReportCutoff` 水位线及缓存集成测试。

use crate::support::{
    insert_event, open_sqlite_db, EventRollupSlice, EventRollupSpec, ManualClock, Migrator,
};
use kxed_core::testing::PluginHarness;
use kxed_plugins::cache::CachePlugin;
use kxed_plugins::rollups::{
    add_duration, untracked, within_marked_tx, within_migration, AppCtxRollups, RollupEngine,
    RollupError, RollupStore, Rollups, RollupsConfig, RollupsGuardMode, RollupsPlugin,
    SnapshotBackend, UnmarkedSourceWriteError, UtcDay, DEFAULT_TABLE_PREFIX,
};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn write_guard_blocks_unmarked_source_writes_and_allows_marked_or_untracked_writes() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);
    let mut cfg = RollupsConfig::default();
    cfg.write_guard_mode = RollupsGuardMode::Enforce;

    let store = RollupStore::new(db.conn.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock));
    let mut engine = RollupEngine::new(store, cfg, snapshot);
    engine.register(EventRollupSpec::<1>::new(day)).unwrap();
    engine
        .write_guard()
        .register_untracked_column("raw_events", "amount");
    let rollups = Rollups::new(engine);

    let id = insert_event(&db.conn, 1, "a", day, base, 10).await;
    let guarded = rollups.write_guard().guard_connection((*db.conn).clone());

    let missing_cursor = guarded
        .execute_unprepared(&format!(
            "UPDATE raw_events SET group_name = 'b' WHERE id = {id}"
        ))
        .await
        .unwrap_err();
    assert!(matches!(
        missing_cursor,
        RollupError::UnmarkedSourceWrite(UnmarkedSourceWriteError::MissingCursorUpdate { .. })
    ));

    let missing_mark = guarded
        .execute_unprepared(&format!(
            "UPDATE raw_events SET group_name = 'b', updated_at = '2026-11-29T01:01:00Z' WHERE id = {id}"
        ))
        .await
        .unwrap_err();
    assert!(matches!(
        missing_mark,
        RollupError::UnmarkedSourceWrite(UnmarkedSourceWriteError::MissingRollupMark { .. })
    ));

    let unmarked_delete = guarded
        .execute_unprepared(&format!("DELETE FROM raw_events WHERE id = {id}"))
        .await
        .unwrap_err();
    assert!(matches!(
        unmarked_delete,
        RollupError::UnmarkedSourceWrite(UnmarkedSourceWriteError::MissingRollupMark { .. })
    ));

    guarded
        .execute_unprepared(&format!(
            "UPDATE raw_events SET amount = 20 WHERE id = {id}"
        ))
        .await
        .unwrap();

    untracked("backfill_non_bucket_col", async {
        guarded
            .execute_unprepared(&format!(
                "UPDATE raw_events SET group_name = 'c' WHERE id = {id}"
            ))
            .await
    })
    .await
    .unwrap();

    within_migration(async {
        guarded
            .execute_unprepared(&format!(
                "UPDATE raw_events SET group_name = 'd' WHERE id = {id}"
            ))
            .await
    })
    .await
    .unwrap();

    within_marked_tx(async {
        let mut tx = guarded.begin().await.unwrap();
        rollups
            .mark_within::<EventRollupSpec<1>>(
                tx.txn(),
                &EventRollupSlice {
                    project_id: 1,
                    day: day.to_string(),
                    group_name: Some("d".to_owned()),
                },
            )
            .await
            .unwrap();
        tx.mark_recorded("event_rollups");
        tx.execute_unprepared(&format!(
            "UPDATE raw_events SET group_name = 'e', updated_at = '2026-11-29T01:02:00Z' WHERE id = {id}"
        ))
        .await
        .unwrap();
        tx.execute_unprepared(&format!("DELETE FROM raw_events WHERE id = {id}"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn report_cutoff_clamps_end_detects_lag_and_caches_by_published_cutoff() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = ManualClock::new(base);

    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .config_override("rollups.scheduler_enabled", false)
        .config_override("rollups.rebuild_delay", "0s")
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("test_rollups_cutoff")))
        .plugin(CachePlugin::new())
        .plugin(
            RollupsPlugin::new()
                .with_rollup(EventRollupSpec::<1>::new(day))
                .with_clock(Arc::new(clock.clone())),
        );
    let mut running = harness.boot().await.unwrap();
    let ctx = running.app().clone();

    let before = ctx.report_cutoff().await.unwrap();
    assert!(before.published_at().is_none());
    assert!(before.is_lagging());
    assert!(before.clamp_end(base).is_none());

    let c1 = add_duration(base, Duration::from_secs(300));
    clock.set(add_duration(c1, Duration::from_secs(30)));
    ctx.rollups().unwrap().run_tick_at(c1).await.unwrap();

    let cutoff1 = ctx.report_cutoff().await.unwrap();
    assert_eq!(cutoff1.published_at(), Some(c1));
    assert!(!cutoff1.is_lagging());
    assert_eq!(
        cutoff1.clamp_end(add_duration(c1, Duration::from_secs(600))),
        Some(c1)
    );
    assert_eq!(cutoff1.rebuilding::<EventRollupSpec<1>>(), None);

    let computes = Arc::new(AtomicUsize::new(0));
    let params = serde_json::json!({ "project_id": 1, "day": day.to_string() });
    let first: i64 = cutoff1
        .remember("daily_summary", &params, Duration::from_secs(300), || {
            let c = computes.clone();
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(101)
            }
        })
        .await
        .unwrap();
    let second: i64 = cutoff1
        .remember("daily_summary", &params, Duration::from_secs(300), || {
            let c = computes.clone();
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(202)
            }
        })
        .await
        .unwrap();
    assert_eq!(first, 101);
    assert_eq!(second, 101);
    assert_eq!(computes.load(Ordering::SeqCst), 1);

    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(add_duration(c2, Duration::from_secs(30)));
    ctx.rollups().unwrap().run_tick_at(c2).await.unwrap();
    clock.advance(Duration::from_secs(1_200));
    ctx.rollups()
        .unwrap()
        .schedule_rebuild("event_rollups", day, day)
        .await
        .unwrap();

    let cutoff2 = ctx.report_cutoff().await.unwrap();
    assert!(cutoff2.is_lagging());
    assert_eq!(cutoff2.rebuilding::<EventRollupSpec<1>>(), Some(day));
    let third: i64 = cutoff2
        .remember("daily_summary", &params, Duration::from_secs(300), || {
            let c = computes.clone();
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(303)
            }
        })
        .await
        .unwrap();
    assert_eq!(third, 303);
    assert_eq!(computes.load(Ordering::SeqCst), 2);

    running.shutdown().await.unwrap();
}
