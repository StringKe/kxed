//! K-064、K-065、K-066 回归测试：核对超限切片不可报 clean、按天重建超限保留待办且有界恢复、完成标记按口径版本与工作范围隔离。

use super::audit_support::{
    FixedClock, StatRollupSpec, insert_raw, parsed_args, read_totals, run_cmd, set_total, setup_db,
};
use crate::rollups::{
    DEFAULT_TABLE_PREFIX, RollupEngine, RollupStore, RollupsConfig, RollupsPlugin, SnapshotBackend,
    UtcDay, add_duration,
};
use kxed_core::testing::PluginHarness;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

/// K-064：覆盖全超限、部分超限、真正空日、有差异完整核对，以及 CLI `rollups check` 输出。
#[tokio::test]
async fn k064_check_range_and_cli_report_unclean_when_oversize_slices_are_skipped() {
    let db = setup_db().await;
    let day = UtcDay::from_ymd(2026, 12, 10).unwrap();
    let empty_day = UtcDay::from_ymd(2026, 12, 11).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = FixedClock::new(base);

    for idx in 0..80 {
        insert_raw(
            &db,
            day,
            &format!("group_{idx:03}"),
            3,
            add_duration(base, Duration::from_secs(10)),
        )
        .await;
    }

    let c1 = add_duration(base, Duration::from_secs(300));
    clock.set(c1);
    let store = RollupStore::new(db.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let snapshot = SnapshotBackend::new(false).with_clock(Arc::new(clock.clone()));
    let mut full_engine = RollupEngine::new(store.clone(), RollupsConfig::default(), snapshot);
    full_engine.register(StatRollupSpec::<1>::new(day)).unwrap();
    full_engine.run_tick_at(c1).await.unwrap();
    set_total(&db, day, "group_000", 99).await;

    let tiny_cfg = RollupsConfig {
        max_recompute_bytes: 4 * 1024,
        ..Default::default()
    };
    let mut tiny_engine = RollupEngine::new(
        store.clone(),
        tiny_cfg.clone(),
        SnapshotBackend::new(false).with_clock(Arc::new(clock.clone())),
    );
    tiny_engine.register(StatRollupSpec::<1>::new(day)).unwrap();
    let all_skipped = tiny_engine
        .check_range("audit_daily_stats", day, day)
        .await
        .unwrap();
    assert_eq!(all_skipped.checked_days, 1);
    assert_eq!(all_skipped.checked_cells, 0);
    assert_eq!(all_skipped.skipped_oversize_slices, 1);
    assert!(!all_skipped.is_clean());

    let empty_report = tiny_engine
        .check_range("audit_daily_stats", empty_day, empty_day)
        .await
        .unwrap();
    assert_eq!(empty_report.checked_days, 1);
    assert_eq!(empty_report.checked_cells, 0);
    assert_eq!(empty_report.skipped_oversize_slices, 0);
    assert!(empty_report.is_clean());

    let full_report = full_engine
        .check_range("audit_daily_stats", day, day)
        .await
        .unwrap();
    assert_eq!(full_report.checked_cells, 80);
    assert_eq!(full_report.mismatched_cells, 1);
    assert_eq!(full_report.skipped_oversize_slices, 0);
    assert!(!full_report.is_clean());

    set_total(&db, day, "group_000", 1).await;
    let huge_group = "h".repeat(2_000);
    insert_raw(
        &db,
        day,
        &huge_group,
        3,
        add_duration(c1, Duration::from_secs(10)),
    )
    .await;
    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    full_engine.run_tick_at(c2).await.unwrap();

    let mut partial_engine = RollupEngine::new(
        store.clone(),
        tiny_cfg,
        SnapshotBackend::new(false).with_clock(Arc::new(clock.clone())),
    );
    partial_engine
        .register(StatRollupSpec::<1>::new(day).with_per_group_day_slices())
        .unwrap();
    let partial_report = partial_engine
        .check_range("audit_daily_stats", day, day)
        .await
        .unwrap();
    assert_eq!(partial_report.checked_cells, 80);
    assert_eq!(partial_report.diff_total(), 0);
    assert_eq!(partial_report.skipped_oversize_slices, 1);
    assert!(!partial_report.is_clean());

    let tmp_dir = tempfile::tempdir().unwrap();
    let db_path = tmp_dir.path().join("k064_cli.sqlite");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let mut running = PluginHarness::new()
        .config_override("database.url", db_url.as_str())
        .config_override("rollups.scheduler_enabled", false)
        .config_override("rollups.max_recompute_bytes", 4096_i64)
        .plugin(crate::seaorm::SeaOrmPlugin::new())
        .plugin(
            RollupsPlugin::new()
                .with_store(Arc::new(store.clone()))
                .with_rollup(StatRollupSpec::<1>::new(day))
                .with_clock(Arc::new(clock.clone())),
        )
        .boot()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let cli_out = run_cmd(
        &ctx,
        &["rollups", "check"],
        &parsed_args(&[
            ("name", "audit_daily_stats"),
            ("from", &day.to_string()),
            ("to", &day.to_string()),
        ]),
    )
    .await
    .unwrap();
    assert!(cli_out.is_failed());
    assert_eq!(cli_out.to_json()["clean"], json!(false));
    assert_eq!(cli_out.to_json()["skipped_oversize_slices"], json!(1));
    running.shutdown().await.unwrap();
}

/// K-065：单片超限后保留待办、单次执行有界不死循环，调大预算恢复且不重写已完成格。
#[tokio::test]
async fn k065_oversize_day_keeps_pending_bounded_and_resumes_without_rewriting_done_cells() {
    let db = setup_db().await;
    let day = UtcDay::from_ymd(2026, 12, 12).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(3_600));
    let clock = FixedClock::new(base);
    let huge_group = "x".repeat(2_000);

    insert_raw(
        &db,
        day,
        "small_a",
        3,
        add_duration(base, Duration::from_secs(10)),
    )
    .await;
    insert_raw(
        &db,
        day,
        &huge_group,
        3,
        add_duration(base, Duration::from_secs(20)),
    )
    .await;

    let c1 = add_duration(base, Duration::from_secs(300));
    clock.set(c1);
    let store = RollupStore::new(db.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let full_cfg = RollupsConfig {
        rebuild_delay: Duration::ZERO,
        ..Default::default()
    };
    let mut full_engine = RollupEngine::new(
        store.clone(),
        full_cfg.clone(),
        SnapshotBackend::new(false).with_clock(Arc::new(clock.clone())),
    );
    full_engine
        .register(StatRollupSpec::<1>::new(day).with_per_group_day_slices())
        .unwrap();
    full_engine.run_tick_at(c1).await.unwrap();

    set_total(&db, day, "small_a", 99).await;
    set_total(&db, day, &huge_group, 88).await;
    full_engine
        .schedule_rebuild("audit_daily_stats", day, day)
        .await
        .unwrap();

    let mut tiny_cfg = full_cfg.clone();
    tiny_cfg.max_recompute_bytes = 4 * 1024;
    let mut tiny_engine = RollupEngine::new(
        store.clone(),
        tiny_cfg,
        SnapshotBackend::new(false).with_clock(Arc::new(clock.clone())),
    );
    tiny_engine
        .register(StatRollupSpec::<1>::new(day).with_per_group_day_slices())
        .unwrap();
    let first = tiny_engine.run_work_at(c1, None).await.unwrap();
    assert_eq!(first.processed_days, 0);
    assert_eq!(first.skipped_oversize_slices, 1);
    assert_eq!(first.written_rows, 1);
    let totals_mid = read_totals(&db, day).await;
    assert_eq!(totals_mid.get("small_a"), Some(&1));
    assert_eq!(totals_mid.get(&huge_group), Some(&88));

    let status_mid = tiny_engine.status().await.unwrap();
    assert_eq!(status_mid.tables[0].rebuild_from, Some(day));
    assert_eq!(status_mid.tables[0].rebuild_next, Some(day));

    let resumed = full_engine.run_work_at(c1, None).await.unwrap();
    assert_eq!(resumed.processed_days, 1);
    assert_eq!(resumed.skipped_oversize_slices, 0);
    assert_eq!(resumed.written_rows, 1);
    let totals_end = read_totals(&db, day).await;
    assert_eq!(totals_end.get("small_a"), Some(&1));
    assert_eq!(totals_end.get(&huge_group), Some(&1));

    let status_end = full_engine.status().await.unwrap();
    assert_eq!(status_end.tables[0].rebuild_from, None);
    assert_eq!(status_end.tables[0].rebuild_next, None);
}

/// K-066：按口径版本和工作范围区分完成标记；覆盖旧重扫标记、旧无作用域标记、重启、同轮并发去重与旧版本拒写。
#[cfg(feature = "cache")]
#[tokio::test]
async fn k066_done_days_scoped_by_version_and_work_with_stale_rejection() {
    use crate::cache::Cache;
    use crate::rollups::RollupLedgerStore;
    use std::sync::atomic::Ordering;

    let db = setup_db().await;
    let shared_cache = Cache::in_memory();
    let day = UtcDay::from_ymd(2026, 12, 14).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(4 * 3_600));
    let clock = FixedClock::new(base);

    for idx in 0..8 {
        insert_raw(
            &db,
            day,
            &format!("g{idx}"),
            3,
            add_duration(base, Duration::from_secs(10 + idx)),
        )
        .await;
    }

    let c1 = add_duration(base, Duration::from_secs(300));
    clock.set(c1);
    let cfg = RollupsConfig {
        rebuild_delay: Duration::ZERO,
        ..Default::default()
    };

    let store_v1 = RollupStore::new(db.clone(), DEFAULT_TABLE_PREFIX)
        .unwrap()
        .with_cache(shared_cache.clone());
    let mut engine_v1 = RollupEngine::new(
        store_v1.clone(),
        cfg.clone(),
        SnapshotBackend::new(false).with_clock(Arc::new(clock.clone())),
    );
    engine_v1.register(StatRollupSpec::<1>::new(day)).unwrap();
    engine_v1.run_tick_at(c1).await.unwrap();
    engine_v1
        .schedule_rescan("audit_daily_stats", day, c1)
        .await
        .unwrap();
    let rescan_report = engine_v1.run_work_at(c1, None).await.unwrap();
    assert_eq!(rescan_report.processed_days, 1);
    store_v1
        .done_days()
        .mark_done("audit_daily_stats", day)
        .await;
    assert_eq!(read_totals(&db, day).await.get("g0"), Some(&1));

    let c2 = add_duration(c1, Duration::from_secs(300));
    clock.set(c2);
    let store_v2_a = RollupStore::new(db.clone(), DEFAULT_TABLE_PREFIX)
        .unwrap()
        .with_cache(shared_cache.clone());
    let spec_v2_a = StatRollupSpec::<2>::new(day);
    let mut engine_v2_a = RollupEngine::new(
        store_v2_a.clone(),
        cfg.clone(),
        SnapshotBackend::new(false).with_clock(Arc::new(clock.clone())),
    );
    engine_v2_a.register(spec_v2_a.clone()).unwrap();
    engine_v2_a.run_tick_at(c2).await.unwrap();

    let rebuild_report = engine_v2_a.run_work_at(c2, None).await.unwrap();
    assert_eq!(rebuild_report.processed_days, 1);
    assert_eq!(rebuild_report.written_rows, 8);
    let totals_v2 = read_totals(&db, day).await;
    for idx in 0..8 {
        assert_eq!(totals_v2.get(&format!("g{idx}")), Some(&3));
    }

    let mut stale_cursor_row = store_v2_a
        .window_row("audit_daily_stats")
        .await
        .unwrap()
        .unwrap();
    stale_cursor_row.rebuild_from = Some(day);
    stale_cursor_row.rebuild_next = Some(day);
    stale_cursor_row.rebuild_after = None;
    store_v2_a.upsert_window(&stale_cursor_row).await.unwrap();

    let store_v2_b = RollupStore::new(db.clone(), DEFAULT_TABLE_PREFIX)
        .unwrap()
        .with_cache(shared_cache.clone());
    let spec_v2_b = StatRollupSpec::<2>::new(day);
    let calls_b = spec_v2_b.recompute_calls.clone();
    let mut engine_v2_b = RollupEngine::new(
        store_v2_b,
        cfg.clone(),
        SnapshotBackend::new(false).with_clock(Arc::new(clock.clone())),
    );
    engine_v2_b.register(spec_v2_b).unwrap();
    let dedup_report = engine_v2_b.run_work_at(c2, None).await.unwrap();
    assert_eq!(dedup_report.processed_days, 0);
    assert_eq!(calls_b.load(Ordering::SeqCst), 0);

    let c3 = add_duration(c2, Duration::from_secs(300));
    clock.set(c3);
    let stale_tick = engine_v1.run_tick_at(c3).await.unwrap();
    assert!(stale_tick.stale_code_version);
    assert_eq!(stale_tick.total_written_rows, 0);

    let stale_work = engine_v1.run_work_at(c3, None).await.unwrap();
    assert_eq!(stale_work.processed_days, 0);
    assert_eq!(stale_work.written_rows, 0);
    assert_eq!(read_totals(&db, day).await.get("g0"), Some(&3));
    let final_status = engine_v2_a.status().await.unwrap();
    assert_eq!(final_status.tables[0].crash_count, 0);
}
