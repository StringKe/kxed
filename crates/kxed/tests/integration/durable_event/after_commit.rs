//! 带 `.within(&txn)` 时全部订阅者在事务提交后才执行：没有 durable 订阅者的事件也一样，回滚则一个都不执行，
//! 缺省与 `every_process` 订阅者读得到同一事务写入的行；派发之后、确认之前丢了租约的记录会再派发一次。

use super::lossy_store::LossyStore;
use super::{app, count, record, sqlite_url, use_log, wait_for, EVENT_LIMIT};
use kxed::prelude::*;
use sea_orm::{ConnectionTrait, DbBackend, Statement, Value};
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

static DATABASE: OnceLock<PathBuf> = OnceLock::new();

#[event]
pub struct Shipped {
    pub n: u64,
}

#[on(Shipped)]
async fn shipped(event: Shipped) {
    let seen = if visible(event.n).await {
        "visible"
    } else {
        "missing"
    };
    record(seen, event.n);
}

#[on(Shipped, every_process)]
async fn shipped_everywhere(event: Shipped) {
    let seen = if visible(event.n).await {
        "everywhere-visible"
    } else {
        "everywhere-missing"
    };
    record(seen, event.n);
}

/// 订阅者另开连接读业务行：读得到说明它在事务提交之后执行。
async fn visible(n: u64) -> bool {
    connect()
        .await
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT n FROM shipments WHERE n = ?",
            [Value::from(n as i64)],
        ))
        .await
        .expect("query")
        .is_some()
}

async fn connect() -> sea_orm::DatabaseConnection {
    let db = DATABASE.get().expect("database path is configured");
    sea_orm::Database::connect(sqlite_url(db))
        .await
        .expect("connect")
}

/// 订阅者与 `/ship` 读写 `db` 里的业务表；多进程场景里表由父进程建好，子进程只登记路径。
pub(super) fn use_database(db: &FsPath) {
    DATABASE
        .set(db.to_path_buf())
        .expect("database path is set once");
}

pub(super) async fn create_shipments(db: &FsPath) -> sea_orm::DatabaseConnection {
    let connection = sea_orm::Database::connect(sqlite_url(db))
        .await
        .expect("connect");
    connection
        .execute_unprepared("CREATE TABLE shipments (n INTEGER PRIMARY KEY)")
        .await
        .expect("create table");
    connection
}

async fn shipments(db: &FsPath) -> sea_orm::DatabaseConnection {
    use_database(db);
    create_shipments(db).await
}

/// `POST /ship/{n}` 在一个事务里写业务行并 `.within` 发出 `Shipped`；`POST /ship-now/{n}` 不带事务立即发出。
pub(super) fn ship_routes(router: &mut kxed::http::Router) {
    router.post("/ship/{n}", ship);
    router.post("/ship-now/{n}", ship_now);
}

async fn ship(ctx: AppCtx, Path(n): Path<u64>) -> std::result::Result<&'static str, AppErr> {
    let connection = connect().await;
    let transaction = connection.begin_write().await.expect("begin");
    insert(&transaction, n).await;
    ctx.emit(Shipped { n }).within(&transaction).await?;
    transaction.commit().await.expect("commit");
    Ok("shipped")
}

async fn ship_now(ctx: AppCtx, Path(n): Path<u64>) -> std::result::Result<&'static str, AppErr> {
    ctx.emit(Shipped { n }).await?;
    Ok("shipped")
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
async fn within_runs_every_subscriber_after_commit_and_never_after_rollback() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let db = directory.path().join("tasks.sqlite");
    let running = app(&db, None).start().await.expect("start");
    let connection = shipments(&db).await;

    let rolled_back = connection.begin_write().await.expect("begin");
    insert(&rolled_back, 300).await;
    running
        .app()
        .emit(Shipped { n: 300 })
        .within(&rolled_back)
        .await
        .expect("emit inside the transaction");
    rolled_back.rollback().await.expect("rollback");

    let committed = connection.begin_write().await.expect("begin");
    insert(&committed, 301).await;
    running
        .app()
        .emit(Shipped { n: 301 })
        .within(&committed)
        .await
        .expect("emit inside the transaction");
    committed.commit().await.expect("commit");

    // 提交的那次已执行，说明回滚的那次早已轮到却不存在。
    wait_for(&log, "both subscribers run after the commit", |log| {
        count(log, "visible", 301) == 1 && count(log, "everywhere-visible", 301) == 1
    })
    .await;
    for kind in ["missing", "everywhere-missing"] {
        assert_eq!(
            count(&log, kind, 301),
            0,
            "{kind}: it ran before the commit"
        );
    }
    for kind in [
        "visible",
        "missing",
        "everywhere-visible",
        "everywhere-missing",
    ] {
        assert_eq!(count(&log, kind, 300), 0, "{kind}: it ran after a rollback");
    }
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dispatch_that_loses_its_lease_before_settling_runs_again_and_settles() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let db = directory.path().join("tasks.sqlite");
    let config = kxed::task::storage::SqlTaskStoreConfig {
        url: sqlite_url(&db).into(),
        ..Default::default()
    };
    let inner = kxed::task::storage::SqlTaskStore::connect(&config)
        .await
        .expect("connect store");
    let store = Arc::new(LossyStore::new(inner));
    let running = app(&db, None)
        .task_store(store.clone())
        .start()
        .await
        .expect("start");
    let connection = shipments(&db).await;

    let transaction = connection.begin_write().await.expect("begin");
    insert(&transaction, 400).await;
    running
        .app()
        .emit(Shipped { n: 400 })
        .within(&transaction)
        .await
        .expect("emit inside the transaction");
    transaction.commit().await.expect("commit");

    wait_for(
        &log,
        "the dispatch runs again after the lost settlement",
        |log| count(log, "visible", 400) >= 2 && count(log, "everywhere-visible", 400) >= 2,
    )
    .await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while store.settled.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the delivery record settles on its second lease");
    let service = running
        .app()
        .state::<kxed::task::TaskService>()
        .expect("task service");
    let backlog = service.backlog().await.expect("backlog");
    assert!(
        backlog.iter().all(|entry| entry.unfinished == 0),
        "{backlog:?}"
    );
    assert_eq!(count(&log, "missing", 400), 0);
    assert_eq!(count(&log, "everywhere-missing", 400), 0);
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
