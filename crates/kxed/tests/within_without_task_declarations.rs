//! 没有任何 `#[task]` 与 durable 订阅者的应用只写 `database.url` 时，Task 存储不沿用业务库：
//! `emit(..).within(&txn)` 返回 `TransactionUnsupported`，业务库里也不建 Task 表。
//! 是否打开存储取决于整个 binary 的声明注册表，所以这个用例自成一个测试二进制，里面不能出现 `#[task]`。
#![cfg(all(feature = "seaorm-sqlite", feature = "testing"))]

use kxed::event::EmitError;
use kxed::plugins::seaorm::sea_orm::{ConnectionTrait, Statement};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn database_url_alone_without_declarations_opens_no_task_storage() {
    let directory = tempfile::tempdir().expect("tempdir");
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("app.sqlite").display()
    );
    let running = start(&url).await;
    assert_unsupported(&emit_within(running.app()).await);
    let database = running.app().db().expect("database");
    let row = database
        .query_one_raw(Statement::from_string(
            database.get_database_backend(),
            TASK_TABLES,
        ))
        .await
        .expect("query sqlite_master")
        .expect("a count row");
    assert_eq!(row.try_get_by_index::<i64>(0).expect("count"), 0);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_in_memory_business_database_without_declarations_leaves_within_unsupported() {
    let running = start("sqlite::memory:").await;
    assert_unsupported(&emit_within(running.app()).await);
    running.shutdown().await.expect("shutdown");
}
