//! 有 Task 声明的应用把 `database.url` 设成内存 SQLite 时 Task 存储不沿用它：每个连接池各是一个库，
//! `.within(&txn)` 的事务不在 Task 存储的库上，发布返回 `task_transaction_database_mismatch`；沿用的相对路径库在集群中被拒绝。

use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

#[event]
pub struct MemoryNoted {
    pub n: u64,
}

#[on(MemoryNoted)]
async fn memory_noted(_event: MemoryNoted) {}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_in_memory_business_database_is_not_joined_by_within() {
    let config = kxed::testing::config()
        .with_override("database.url", "sqlite::memory:")
        .expect("override");
    let running = App::new()
        .config(config)
        .plugin(SeaOrmPlugin::new())
        .start()
        .await
        .expect("start");
    let app = running.app();
    let transaction = app
        .db()
        .expect("database")
        .begin_write()
        .await
        .expect("begin");
    let error = app
        .emit(MemoryNoted { n: 1 })
        .within(&transaction)
        .await
        .expect_err("the Task storage is another in-memory database");
    transaction.rollback().await.expect("rollback");
    assert_eq!(
        error.code(),
        "task_transaction_database_mismatch",
        "{error}"
    );
    running.shutdown().await.expect("shutdown");
}

/// 沿用业务库的 Task 存储是相对路径 SQLite 时集群拒绝启动，文案点名用户实际写过的 `database.url`。
#[test]
fn a_followed_relative_business_database_names_database_url_when_clustered() {
    let relative = format!("within-split-{}.sqlite", std::process::id());
    let config = kxed::testing::config()
        .with_override("database.url", format!("sqlite://{relative}?mode=rwc"))
        .and_then(|loader| loader.with_override("fabric.seeds", ["127.0.0.1:9"]))
        .and_then(|loader| loader.with_override("fabric.placement.expected_nodes", 2))
        .expect("override");
    let report = App::new()
        .config(config)
        .plugin(SeaOrmPlugin::new())
        .check_config();
    let split = report
        .errors
        .iter()
        .find(|error| error.contains("fabric.allow_process_local = [\"task_storage\"]"))
        .unwrap_or_else(|| panic!("no Task storage split: {report}"));
    assert!(split.contains("database.url"), "{split}");
    assert!(!std::path::Path::new(&relative).exists());
}
