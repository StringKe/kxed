//! 命令进程不运行后台 relay：outbox 留到 `search relay run` 手动推进，`search status` 看到的积压不会被后台消费。

use super::poison::Poison;
use crate::sync::support::{item, Item, POISON_TABLE, TABLE};
use kxed_core::command::{command_registrations, CommandProcess, Output, ParsedArgs, USAGE_CODE};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseConnection, TransactionTrait,
};
use kxed_plugins::seaorm::SeaOrmPlugin;
use kxed_plugins::search::sync::{migrate as migrate_search_sync, SyncRegistry};
use kxed_plugins::search::{Scope, Search, SearchPlugin, SearchRequest, Searchable};
use serde_json::json;

pub(super) async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (registration.parse)(args).unwrap();
    (registration.run)(parsed, ctx.clone()).await
}

fn index_args() -> ParsedArgs {
    let mut args = ParsedArgs::new();
    args.push("index", Item::INDEX);
    args
}

async fn record_one(db: &DatabaseConnection, search: &Search) {
    let table = Table::create()
        .table(TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(128).not_null())
        .col(ColumnDef::new("hidden").boolean().not_null())
        .to_owned();
    db.execute(&table).await.unwrap();
    let transaction = db.begin().await.unwrap();
    let model = item::ActiveModel {
        id: Set(7),
        title: Set("manual".to_owned()),
        hidden: Set(false),
    }
    .insert(&transaction)
    .await
    .unwrap();
    search.record::<Item>(&transaction, &model).await.unwrap();
    transaction.commit().await.unwrap();
}

fn pending(output: &Output) -> serde_json::Value {
    output.to_json()[0]["pending"].clone()
}

#[tokio::test]
async fn a_command_process_leaves_the_outbox_to_manual_rounds() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("cli.db").display());
    let mut running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .config_override("search.sync.poll_interval", "10ms")
        .state(CommandProcess)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new().with_sync(SyncRegistry::new().register::<Item>()))
        .boot()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let db = running.require_state::<DatabaseConnection>().unwrap();
    migrate_search_sync(&db).await.unwrap();
    let search = running.require_state::<Search>().unwrap();
    record_one(&db, &search).await;

    let before = run(&ctx, &["search", "status"], &index_args())
        .await
        .unwrap();
    assert_eq!(pending(&before), json!(1));
    let round = run(&ctx, &["search", "relay", "run"], &ParsedArgs::new())
        .await
        .unwrap();
    assert_eq!(round.to_json()["claimed"], json!(1));
    let after = run(&ctx, &["search", "status"], &ParsedArgs::new())
        .await
        .unwrap();
    assert_eq!(pending(&after), json!(0));
    let request = SearchRequest::new(Scope::global()).text("manual");
    assert_eq!(search.keys::<Item>(request).await.unwrap().keys, ["7"]);

    let mut unknown = ParsedArgs::new();
    unknown.push("index", "missing");
    let error = run(&ctx, &["search", "status"], &unknown)
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some(USAGE_CODE));
    running.shutdown().await.unwrap();
}

/// 三行在回读时 panic，各成一条 dead letter。
async fn record_three_poisoned(db: &DatabaseConnection, search: &Search) {
    let table = Table::create()
        .table(POISON_TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(128).null())
        .to_owned();
    db.execute(&table).await.unwrap();
    let transaction = db.begin().await.unwrap();
    for id in 1..=3 {
        let sql = format!("INSERT INTO {POISON_TABLE} (id, title) VALUES ({id}, 'bad document')");
        transaction.execute_unprepared(&sql).await.unwrap();
        search
            .record_change(&transaction, Poison::INDEX, &id.to_string())
            .await
            .unwrap();
    }
    transaction.commit().await.unwrap();
}

fn poison_args(limit: &str) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    args.push("index", Poison::INDEX);
    args.push("limit", limit);
    args
}

fn keys(page: &serde_json::Value) -> Vec<String> {
    let rows = page["items"].as_array().expect("one row per dead letter");
    rows.iter()
        .map(|row| row["key"].as_str().expect("key").to_owned())
        .collect()
}

/// `search dead list` 按 id 分页，还有下一页时 `next` 是续读的 id；`search dead retry` 按 id 或 `--all` 把 dead letter 放回 outbox，`--all` 一次有上界、按 `next` 续接。
#[tokio::test]
async fn dead_letters_are_listed_in_pages_and_requeued_from_the_command_line() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("cli.db").display());
    let mut running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .state(CommandProcess)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new().with_sync(SyncRegistry::new().register::<Poison>()))
        .boot()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let db = running.require_state::<DatabaseConnection>().unwrap();
    migrate_search_sync(&db).await.unwrap();
    let search = running.require_state::<Search>().unwrap();
    record_three_poisoned(&db, &search).await;
    let round = run(&ctx, &["search", "relay", "run"], &ParsedArgs::new())
        .await
        .unwrap();
    assert_eq!(round.to_json()["dead_lettered"], json!(3));

    let list = ["search", "dead", "list"];
    let first = run(&ctx, &list, &poison_args("2")).await.unwrap().to_json();
    assert_eq!(keys(&first).len(), 2, "{first}");
    let next = first["next"].as_str().expect("a following page").to_owned();
    assert_eq!(first["items"][1]["id"].to_string(), next, "{first}");
    let reason = first["items"][0]["reason"].as_str().expect("reason");
    assert!(reason.contains("panicked"), "{reason}");
    let mut after = poison_args("2");
    after.push("after", next.as_str());
    let last = run(&ctx, &list, &after).await.unwrap().to_json();
    assert!(last["next"].is_null(), "{last}");
    let mut seen = keys(&first);
    seen.extend(keys(&last));
    seen.sort();
    assert_eq!(seen, ["1", "2", "3"]);

    // 按 id 重放只动指定的 dead letter，不存在的 id 跳过；按 `--all` 重放一次有上界，读满上界且后面还有时停下并给出 `next`，从它续接。
    let mut chosen = ParsedArgs::new();
    let first_id = first["items"][0]["id"].to_string();
    chosen
        .push("index", Poison::INDEX)
        .push("ids", first_id.as_str());
    chosen.push("ids", "999999");
    let one = run(&ctx, &["search", "dead", "retry"], &chosen)
        .await
        .unwrap();
    assert_eq!(
        one.to_json(),
        json!({ "index": Poison::INDEX, "retried": 1, "next": null })
    );
    let second = first["items"][1]["id"].as_u64().expect("id");
    let bounded = search.replay_dead_letters(Poison::INDEX, None, 1).await;
    assert_eq!(
        (bounded.replayed, bounded.next, bounded.interrupted),
        (1, Some(second), None)
    );
    let retry = ["search", "dead", "retry"];
    let mut resumed = ParsedArgs::new();
    resumed.push("index", Poison::INDEX).set_flag("all");
    resumed.push("after", second.to_string().as_str());
    let retried = run(&ctx, &retry, &resumed).await.unwrap();
    assert!(!retried.is_failed());
    assert_eq!(
        retried.to_json(),
        json!({ "index": Poison::INDEX, "retried": 1, "next": null })
    );
    let emptied = run(&ctx, &list, &poison_args("2")).await.unwrap();
    assert_eq!(emptied.to_json(), json!({ "items": [], "next": null }));
    let status = run(&ctx, &["search", "status"], &poison_args("2")).await;
    assert_eq!(status.unwrap().to_json()[0]["pending"], json!(3));
    running.shutdown().await.unwrap();
}

/// 内存库上命令进程读到的是自己的空 outbox：读命令与 `relay run` 都以 503 拒绝，不报「没有积压」。
#[tokio::test]
async fn an_in_memory_database_refuses_the_search_commands() {
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .state(CommandProcess)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new().with_sync(SyncRegistry::new().register::<Item>()))
        .boot()
        .await
        .unwrap();
    for path in [&["search", "status"][..], &["search", "relay", "run"][..]] {
        let error = run(running.app(), path, &ParsedArgs::new())
            .await
            .unwrap_err();
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE, "{path:?}");
        assert!(
            error.to_string().contains("process-local"),
            "{path:?}: {error}"
        );
    }
    running.shutdown().await.unwrap();
}

/// 没有 `with_sync` 时不发布 `SyncRelay`，命令给出注册方法而不是空结果。
#[tokio::test]
async fn search_commands_name_the_missing_sync_registration() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("cli.db").display());
    let mut running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .config_override("search.engine", "memory")
        .state(CommandProcess)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new())
        .boot()
        .await
        .unwrap();
    let error = run(running.app(), &["search", "status"], &ParsedArgs::new())
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(error.to_string().contains("with_sync"), "{error}");
    running.shutdown().await.unwrap();
}
