//! 改索引名后旧名字下的行没有进程处理：`search outbox list` 标出未登记的名字，`search outbox purge` 清除它们，relay 的下一次积压统计把旧名字的 gauge 置零，积压告警随之消失。

use super::commands::run;
use super::metrics::sample;
use crate::sync::support::Item;
use kxed_core::command::{CommandProcess, ParsedArgs, USAGE_CODE};
use kxed_core::testing::PluginHarness;
use kxed_plugins::seaorm::SeaOrmPlugin;
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_plugins::search::sync::{
    DEAD_LETTER_TABLE, SyncRegistry, SyncRelay, migrate as migrate_search_sync,
};
use kxed_plugins::search::{Search, SearchPlugin, Searchable};
use metrics_exporter_prometheus::PrometheusBuilder;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const RENAMED: &str = "sync_items_v1";

fn index_args(index: &str) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    args.push("index", index);
    args
}

#[tokio::test]
async fn outbox_rows_of_an_unregistered_index_are_listed_purged_and_leave_the_backlog_gauges() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("cli.db").display());
    let registry = || SyncRegistry::new().register::<Item>();
    let mut running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .state(CommandProcess)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new().with_sync(registry()))
        .boot()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let db = running.require_state::<DatabaseConnection>().unwrap();
    migrate_search_sync(&db).await.unwrap();
    let search = running.require_state::<Search>().unwrap();
    search.record_change(&*db, RENAMED, "1").await.unwrap();
    let dead = format!(
        "INSERT INTO {DEAD_LETTER_TABLE} (id, index_name, item_key, seq, reason, attempts, failed_at) \
         VALUES (1, '{RENAMED}', '2', 1, 'engine rejected', 3, 0)"
    );
    db.execute_unprepared(&dead).await.unwrap();
    let relay =
        SyncRelay::new(search.clone(), Arc::new(registry())).with_status_interval(Duration::ZERO);
    relay.run_once().await.unwrap();
    let labels = format!("index=\"{RENAMED}\"");
    assert_eq!(
        sample(&handle, "kxed_search_sync_pending_rows", &labels),
        Some(1.0)
    );

    let list = ["search", "outbox", "list"];
    let listed = run(&ctx, &list, &ParsedArgs::new())
        .await
        .unwrap()
        .to_json();
    assert_eq!(listed[0]["index"], json!(RENAMED), "{listed}");
    assert_eq!(listed[0]["registered"], json!(false), "{listed}");
    assert_eq!(
        (
            listed[0]["pending"].clone(),
            listed[0]["dead_letters"].clone()
        ),
        (json!(1), json!(1))
    );

    let purge = ["search", "outbox", "purge"];
    let refused = run(&ctx, &purge, &index_args(Item::INDEX))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some(USAGE_CODE));
    let purged = run(&ctx, &purge, &index_args(RENAMED)).await.unwrap();
    assert_eq!(
        purged.to_json(),
        json!({ "index": RENAMED, "outbox": 1, "dead_letters": 1 })
    );
    let again = run(&ctx, &purge, &index_args(RENAMED)).await.unwrap();
    assert_eq!(
        again.to_json(),
        json!({ "index": RENAMED, "outbox": 0, "dead_letters": 0 })
    );

    relay.run_once().await.unwrap();
    assert_eq!(
        sample(&handle, "kxed_search_sync_pending_rows", &labels),
        Some(0.0)
    );
    assert_eq!(
        sample(&handle, "kxed_search_sync_lag_seconds", &labels),
        Some(0.0)
    );
    let emptied = run(&ctx, &list, &ParsedArgs::new()).await.unwrap();
    assert_eq!(emptied.to_json(), json!([]));
    drop((db, search, relay));
    running.shutdown().await.unwrap();
}
