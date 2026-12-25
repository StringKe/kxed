//! `FactFeed` / `SourceFacts` / `SinceCursor`（含 503 + `Retry-After: 60`）与全部 6 条运维 CLI 命令全链路集成测试。

use crate::support::{
    EventRollupSpec, ManualClock, Migrator, corrupt_cell, insert_event, open_sqlite_db,
};
use kxed_core::command::{Output, ParsedArgs, command_registrations};
use kxed_core::http::StatusCode;
use kxed_core::http::header::RETRY_AFTER;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::rollups::{
    AppCtxRollups, FactFeed, FactPageOptions, FactSourceSpec, RollupError, RollupsPlugin,
    SourceFacts, UtcDay, add_duration, datetime_to_micros, into_fact_http_response,
    require_published_cutoff,
};
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

async fn run_cmd(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("command {path:?} is not declared"));
    let parsed = (registration.parse)(args).unwrap();
    (registration.run)(parsed, ctx.clone()).await
}

fn parsed_args(pairs: &[(&'static str, &str)]) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    for &(name, value) in pairs {
        args.push(name, value);
    }
    args
}

#[tokio::test]
async fn fact_feed_paginates_across_multiple_sources_counts_daily_and_returns_503_before_cutoff() {
    let db = open_sqlite_db().await;
    db.conn
        .execute_unprepared(
            "CREATE TABLE fact_orders (\
             id INTEGER PRIMARY KEY, member_id TEXT NOT NULL, \
             occurred_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, \
             amount BIGINT, currency TEXT, voided INTEGER NOT NULL DEFAULT 0)",
        )
        .await
        .unwrap();
    db.conn
        .execute_unprepared(
            "CREATE TABLE fact_refunds (\
             id INTEGER PRIMARY KEY, member_id TEXT NOT NULL, \
             occurred_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, \
             amount BIGINT, currency TEXT, voided INTEGER NOT NULL DEFAULT 0)",
        )
        .await
        .unwrap();

    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let t1 = add_duration(day.start_datetime(), Duration::from_secs(60));
    let t2 = add_duration(day.start_datetime(), Duration::from_secs(120));
    let cutoff = add_duration(day.start_datetime(), Duration::from_secs(180));
    let t_after = add_duration(day.start_datetime(), Duration::from_secs(240));

    let sqls = [
        format!(
            "INSERT INTO fact_orders VALUES (1, 'm1', {}, {}, 500, 'USD', 0)",
            datetime_to_micros(t1),
            datetime_to_micros(t1)
        ),
        format!(
            "INSERT INTO fact_refunds VALUES (1, 'm1', {}, {}, 100, 'USD', 0)",
            datetime_to_micros(t1),
            datetime_to_micros(t1)
        ),
        format!(
            "INSERT INTO fact_orders VALUES (2, 'm2', {}, {}, 800, 'USD', 0)",
            datetime_to_micros(t2),
            datetime_to_micros(t2)
        ),
        format!(
            "INSERT INTO fact_orders VALUES (3, 'm3', {}, {}, 999, 'USD', 0)",
            datetime_to_micros(t_after),
            datetime_to_micros(t_after)
        ),
    ];
    for sql in sqls {
        db.conn.execute_unprepared(&sql).await.unwrap();
    }

    let order_spec = FactSourceSpec::new("fact_orders", "commerce")
        .unwrap()
        .with_amount_column("amount")
        .unwrap()
        .with_currency_column("currency")
        .unwrap()
        .with_voided_column("voided")
        .unwrap()
        .with_version(2);
    let refund_spec = FactSourceSpec::new("fact_refunds", "commerce")
        .unwrap()
        .with_amount_column("amount")
        .unwrap();
    let feed = SourceFacts::new()
        .register("order", order_spec)
        .unwrap()
        .register("refund", refund_spec)
        .unwrap();

    let page1 = feed
        .list_facts(&db.conn, cutoff, &FactPageOptions::new(2))
        .await
        .unwrap();
    assert_eq!(page1.items.len(), 2);
    assert_eq!(
        (
            page1.items[0].fact.as_str(),
            page1.items[0].source_id.as_str()
        ),
        ("order", "1")
    );
    assert_eq!(
        (
            page1.items[1].fact.as_str(),
            page1.items[1].source_id.as_str()
        ),
        ("refund", "1")
    );
    assert!(page1.next_cursor.is_some());

    let page2 = feed
        .list_facts(
            &db.conn,
            cutoff,
            &FactPageOptions::new(2).with_since_cursor(page1.next_cursor.unwrap()),
        )
        .await
        .unwrap();
    assert_eq!(page2.items.len(), 1);
    assert_eq!(
        (
            page2.items[0].fact.as_str(),
            page2.items[0].source_id.as_str()
        ),
        ("order", "2")
    );
    assert!(page2.next_cursor.is_none());

    let counts = feed.count_facts(&db.conn, cutoff, day, day).await.unwrap();
    assert_eq!(counts.len(), 2);
    assert_eq!(counts[0].count, 2);
    assert_eq!(counts[1].count, 1);

    let err_resp =
        into_fact_http_response::<serde_json::Value>(Err(RollupError::CutoffNotPublished));
    assert_eq!(err_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        err_resp
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("60")
    );
}

#[tokio::test]
async fn rollup_cli_commands_run_check_refresh_and_reset_crash_end_to_end() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let base = add_duration(day.start_datetime(), Duration::from_secs(4 * 3_600));
    let clock = ManualClock::new(add_duration(base, Duration::from_secs(360)));

    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .config_override("rollups.scheduler_enabled", false)
        .config_override("rollups.rebuild_delay", "0s")
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("test_rollups_cli")))
        .plugin(
            RollupsPlugin::new()
                .with_rollup(EventRollupSpec::<1>::new(day))
                .with_clock(Arc::new(clock.clone())),
        );
    let mut running = harness.boot().await.unwrap();
    let ctx = running.app().clone();

    let cutoff_before = ctx.report_cutoff().await.unwrap();
    assert_eq!(
        require_published_cutoff(&cutoff_before),
        Err(RollupError::CutoffNotPublished)
    );

    insert_event(
        &db.conn,
        1,
        "cli_g",
        day,
        add_duration(base, Duration::from_secs(10)),
        3,
    )
    .await;

    let run_out = run_cmd(&ctx, &["rollups", "run"], &ParsedArgs::new())
        .await
        .unwrap();
    assert_eq!(run_out.to_json()["written_rows"], json!(1));

    let status_out = run_cmd(&ctx, &["rollups", "status"], &ParsedArgs::new())
        .await
        .unwrap();
    let rows = status_out.to_json();
    assert_eq!(rows[0]["rollup"], json!("event_rollups"));
    assert_eq!(rows[0]["code_version"], json!(1));

    let check_clean = run_cmd(
        &ctx,
        &["rollups", "check"],
        &parsed_args(&[
            ("name", "event_rollups"),
            ("from", &day.to_string()),
            ("to", &day.to_string()),
        ]),
    )
    .await
    .unwrap();
    assert!(!check_clean.is_failed());
    assert_eq!(check_clean.to_json()["clean"], json!(true));

    corrupt_cell(&db.conn, 1, day, "cli_g", 77).await;
    let check_dirty = run_cmd(
        &ctx,
        &["rollups", "check"],
        &parsed_args(&[
            ("name", "event_rollups"),
            ("from", &day.to_string()),
            ("to", &day.to_string()),
        ]),
    )
    .await
    .unwrap();
    assert!(check_dirty.is_failed());
    assert_eq!(check_dirty.to_json()["mismatched_cells"], json!(1));

    let refresh_out = run_cmd(
        &ctx,
        &["rollups", "refresh"],
        &parsed_args(&[
            ("name", "event_rollups"),
            ("from", &day.to_string()),
            ("to", &day.to_string()),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(refresh_out.to_json()["scheduled"], json!(true));

    let worker_out = run_cmd(
        &ctx,
        &["rollups", "worker", "run"],
        &parsed_args(&[("max-days", "5")]),
    )
    .await
    .unwrap();
    assert!(worker_out.to_json()["processed_days"].as_u64().unwrap() >= 1);

    let check_fixed = run_cmd(
        &ctx,
        &["rollups", "check"],
        &parsed_args(&[
            ("name", "event_rollups"),
            ("from", &day.to_string()),
            ("to", &day.to_string()),
        ]),
    )
    .await
    .unwrap();
    assert!(!check_fixed.is_failed());

    let reset_out = run_cmd(
        &ctx,
        &["rollups", "crash", "reset"],
        &parsed_args(&[("name", "event_rollups"), ("day", &day.to_string())]),
    )
    .await
    .unwrap();
    assert_eq!(reset_out.to_json()["rollup"], json!("event_rollups"));

    for destructive_path in [
        &["rollups", "refresh"][..],
        &["rollups", "crash", "reset"][..],
    ] {
        let reg = command_registrations()
            .into_iter()
            .find(|r| r.path == destructive_path)
            .unwrap();
        assert!(reg.destructive, "{destructive_path:?} must be destructive");
    }

    running.shutdown().await.unwrap();
}
