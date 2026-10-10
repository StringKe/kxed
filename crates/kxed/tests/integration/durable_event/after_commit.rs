//! 带 `.within(&txn)` 时全部订阅者在事务提交后才执行：没有 durable 订阅者的事件也一样，回滚则一个都不执行，
//! 缺省订阅者读得到同一事务写入的行。

use super::in_process::begin_immediate;
use super::{app, count, record, sqlite_url, use_log, wait_for};
use kxed::prelude::*;
use sea_orm::{ConnectionTrait, DbBackend, Statement, Value};
use std::path::PathBuf;
use std::sync::OnceLock;

static DATABASE: OnceLock<PathBuf> = OnceLock::new();

#[event]
pub struct Shipped {
    pub n: u64,
}

#[on(Shipped)]
async fn shipped(event: Shipped) {
    let db = DATABASE.get().expect("database path is configured");
    let connection = sea_orm::Database::connect(sqlite_url(db))
        .await
        .expect("connect");
    let row = connection
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT n FROM shipments WHERE n = ?",
            [Value::from(event.n as i64)],
        ))
        .await
        .expect("query");
    record(if row.is_some() { "visible" } else { "missing" }, event.n);
}

async fn insert(transaction: &sea_orm::DatabaseTransaction, n: u64) {
    transaction
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO shipments (n) VALUES (?)",
            [Value::from(n as i64)],
        ))
        .await
        .expect("insert");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn within_runs_default_subscribers_after_commit_and_never_after_rollback() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let db = directory.path().join("tasks.sqlite");
    DATABASE.set(db.clone()).expect("database path is set once");
    let running = app(&db, None).start().await.expect("start");
    let connection = sea_orm::Database::connect(sqlite_url(&db))
        .await
        .expect("connect");
    connection
        .execute_unprepared("CREATE TABLE shipments (n INTEGER PRIMARY KEY)")
        .await
        .expect("create table");

    let rolled_back = begin_immediate(&connection).await;
    insert(&rolled_back, 300).await;
    running
        .app()
        .emit(Shipped { n: 300 })
        .within(&rolled_back)
        .await
        .expect("emit inside the transaction");
    rolled_back.rollback().await.expect("rollback");

    let committed = begin_immediate(&connection).await;
    insert(&committed, 301).await;
    running
        .app()
        .emit(Shipped { n: 301 })
        .within(&committed)
        .await
        .expect("emit inside the transaction");
    committed.commit().await.expect("commit");

    // 提交的那次已执行，说明回滚的那次早已轮到却不存在。
    wait_for(
        &log,
        "the default subscriber runs after the commit",
        |log| count(log, "visible", 301) == 1,
    )
    .await;
    assert_eq!(count(&log, "missing", 301), 0, "it ran before the commit");
    assert_eq!(count(&log, "visible", 300) + count(&log, "missing", 300), 0);
    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn within_without_sql_task_storage_is_unsupported() {
    use sea_orm::TransactionTrait;
    let mut running = kxed::testing::PluginHarness::new()
        .plugin(kxed_task::TaskPlugin::new(
            kxed_task::TaskSettings::default(),
        ))
        .boot()
        .await
        .expect("boot");
    let connection = sea_orm::Database::connect("sqlite::memory:")
        .await
        .expect("connect");
    let transaction = connection.begin().await.expect("begin");
    let error = running
        .app()
        .emit(Shipped { n: 1 })
        .within(&transaction)
        .await
        .expect_err("memory mode cannot join the caller transaction");
    assert!(
        matches!(error, kxed::event::EmitError::TransactionUnsupported),
        "{error}"
    );
    running.shutdown().await.expect("shutdown");
}
