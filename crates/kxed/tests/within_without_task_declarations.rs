//! 没有任何 `#[task]` 与 durable 订阅者的应用只写 `database.url` 时，Task 存储不沿用业务库：
//! `emit(..).within(&txn)` 返回 `TransactionUnsupported`，业务库里也不建 Task 表，只建维护状态的共享控制表。
//! 是否打开存储取决于整个 binary 的声明注册表，所以这个用例自成一个测试二进制，里面不能出现 `#[task]`。
#![cfg(all(feature = "seaorm-sqlite", feature = "testing"))]

use kxed::config::ConfigLoader;
use kxed::event::EmitError;
use kxed::plugins::seaorm::sea_orm::{ConnectionTrait, Statement};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;
use kxed::serde_json::{self, json, Value};
use kxed::testing::EVENT_LIMIT;
use std::time::Duration;

#[event]
pub struct Noted {
    pub n: u64,
}

#[on(Noted)]
async fn noted(_event: Noted) {}

const TASK_TABLES: &str = "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('kxed_task_records', 'kxed_cron_schedules')";

async fn start(url: &str) -> kxed::app::Running {
    let config = kxed::testing::config()
        .with_override("database.url", url)
        .expect("override");
    App::new()
        .config(config)
        .plugin(SeaOrmPlugin::new())
        .routes(|router| {
            router.get("/hello", || async { "hello" });
        })
        .start()
        .await
        .expect("start")
}

async fn emit_within(app: &AppCtx) -> EmitError {
    let transaction = app
        .db()
        .expect("database")
        .begin_write()
        .await
        .expect("begin");
    let error = app
        .emit(Noted { n: 1 })
        .within(&transaction)
        .await
        .expect_err("no Task storage is open to join the transaction");
    transaction.rollback().await.expect("rollback");
    error
}

fn assert_unsupported(error: &EmitError) {
    assert!(
        matches!(error, EmitError::TransactionUnsupported),
        "{error}"
    );
    assert_eq!(error.code(), "event_transaction_unsupported");
    let message = error.to_string();
    assert!(message.contains("tasks.storage.url"), "{message}");
}

async fn task_tables(app: &AppCtx) -> i64 {
    let database = app.db().expect("database");
    let row = database
        .query_one_raw(Statement::from_string(
            database.get_database_backend(),
            TASK_TABLES,
        ))
        .await
        .expect("query sqlite_master")
        .expect("a count row");
    row.try_get_by_index::<i64>(0).expect("count")
}

fn file_url(directory: &tempfile::TempDir) -> String {
    let path = directory.path().join("app.sqlite");
    format!("sqlite://{}?mode=rwc", path.display())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn database_url_alone_without_declarations_opens_no_task_storage() {
    let directory = tempfile::tempdir().expect("tempdir");
    let running = start(&file_url(&directory)).await;
    assert_unsupported(&emit_within(running.app()).await);
    assert_eq!(task_tables(running.app()).await, 0);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_in_memory_business_database_without_declarations_leaves_within_unsupported() {
    let running = start("sqlite::memory:").await;
    assert_unsupported(&emit_within(running.app()).await);
    running.shutdown().await.expect("shutdown");
}

async fn maintenance(url: &str, argv: &[&str]) -> Value {
    let clustered = ConfigLoader::testing()
        .with_override("database.url", url)
        .and_then(|loader| loader.with_override("fabric.seeds", json!(["10.0.0.2:7946"])))
        .expect("override");
    let outcome = App::new()
        .without_logging()
        .config(clustered)
        .plugin(SeaOrmPlugin::new())
        .call(argv.iter().copied())
        .await;
    assert_eq!(outcome.code, 0, "{}\n{}", outcome.stdout, outcome.stderr);
    serde_json::from_str(&outcome.stdout).expect("one JSON document")
}

/// 服务进程每个 `tasks.storage.poll_interval` 读一次控制行，写入之后在 `EVENT_LIMIT` 内跟上。
async fn until_status(running: &kxed::app::Running, expected: u16) {
    let client = kxed::testing::reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let url = format!("http://{}/hello", running.http_addr());
    let settled = tokio::time::timeout(EVENT_LIMIT, async {
        while client
            .get(&url)
            .send()
            .await
            .ok()
            .map(|r| r.status().as_u16())
            != Some(expected)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    settled
        .await
        .unwrap_or_else(|_| panic!("/hello did not answer {expected} within EVENT_LIMIT"));
}

/// 多进程配置的命令进程只靠 `database.url` 就把维护状态写进业务库的共享控制表，服务进程据此回 503，业务库里仍没有 Task 表。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn database_url_alone_shares_the_maintenance_state() {
    let directory = tempfile::tempdir().expect("tempdir");
    let url = file_url(&directory);
    let running = start(&url).await;
    let down = maintenance(&url, &["down", "--force", "--json"]).await;
    assert_eq!(down["scope"], "shared", "{down}");
    assert_eq!(down["file"], Value::Null, "{down}");
    until_status(&running, 503).await;
    let up = maintenance(&url, &["up", "--json"]).await;
    assert_eq!(up["scope"], "shared", "{up}");
    until_status(&running, 200).await;
    assert_eq!(task_tables(running.app()).await, 0);
    running.shutdown().await.expect("shutdown");
}
