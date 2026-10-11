//! 命令进程不运行后台 relay：outbox 留到 `search relay run` 手动推进，`search status` 看到的积压不会被后台消费。

use crate::sync::fixture::{item, Item, TABLE};
use kxed_core::command::{command_decls, CommandProcess, Output, ParsedArgs, USAGE_CODE};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_plugin_seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseConnection, TransactionTrait,
};
use kxed_plugin_seaorm::SeaOrmPlugin;
use kxed_plugin_search::sync::SyncRegistry;
use kxed_plugin_search::{Scope, Search, SearchPlugin, SearchRequest, Searchable};
use serde_json::json;

async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let decl = command_decls()
        .into_iter()
        .find(|decl| decl.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (decl.parse)(args).unwrap();
    (decl.run)(parsed, ctx.clone()).await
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
    search
        .record::<Item, _>(&transaction, &model)
        .await
        .unwrap();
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
