//! 带 `.within(&txn)` 时全部订阅者在事务提交后才执行：没有 durable 订阅者的事件也一样，回滚则一个都不执行，
//! 缺省与 `every_process` 订阅者读得到同一事务写入的行；派发之后、确认之前丢了租约的记录会再派发一次。

use super::lossy_store::LossyStore;
use super::{app, count, record, sqlite_url, use_log, wait_for, EVENT_LIMIT};
use kxed::prelude::*;
use sea_orm::{ConnectionTrait, Statement};
use std::path::Path as FsPath;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// 业务表所在的库与表名；真实库轮次里多个用例共用一个库，表名各带自己的后缀。
struct Business {
    url: String,
    table: String,
}

static DATABASE: OnceLock<Business> = OnceLock::new();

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

fn business() -> &'static Business {
    DATABASE.get().expect("business database is configured")
}

/// 订阅者另开连接读业务行：读得到说明它在事务提交之后执行。`n` 是整数，直接写进语句，不必区分各库的占位符。
async fn visible(n: u64) -> bool {
    let connection = connect().await;
    let backend = connection.get_database_backend();
    let sql = format!("SELECT n FROM {} WHERE n = {n}", business().table);
    let row = connection
        .query_one_raw(Statement::from_string(backend, sql))
        .await
        .expect("query");
    row.is_some()
}

async fn connect() -> sea_orm::DatabaseConnection {
    sea_orm::Database::connect(business().url.as_str())
        .await
        .expect("connect")
}

/// 订阅者与 `/ship` 读写 `url` 库里的 `table`；多进程场景里表由父进程建好，子进程只登记。
pub(super) fn use_database(url: &str, table: &str) {
    let business = Business {
        url: url.to_owned(),
        table: table.to_owned(),
    };
    if DATABASE.set(business).is_err() {
        panic!("business database is set once");
    }
}

pub(super) async fn create_shipments(url: &str, table: &str) -> sea_orm::DatabaseConnection {
    let connection = sea_orm::Database::connect(url).await.expect("connect");
    connection
        .execute_unprepared(&format!("CREATE TABLE {table} (n BIGINT PRIMARY KEY)"))
        .await
        .expect("create table");
    connection
}

/// 登记并建表，返回开事务用的连接。
pub(super) async fn shipments_at(url: &str, table: &str) -> sea_orm::DatabaseConnection {
    use_database(url, table);
    create_shipments(url, table).await
}

async fn shipments(db: &FsPath) -> sea_orm::DatabaseConnection {
    shipments_at(&sqlite_url(db), "shipments").await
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

pub(super) async fn insert(transaction: &sea_orm::DatabaseTransaction, n: u64) {
    let sql = format!("INSERT INTO {} (n) VALUES ({n})", business().table);
    transaction.execute_unprepared(&sql).await.expect("insert");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn within_runs_every_subscriber_after_commit_and_never_after_rollback() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let db = directory.path().join("tasks.sqlite");
    let running = app(&db, None).start().await.expect("start");
    let connection = shipments(&db).await;
    within_runs_after_commit_only(running.app(), &connection, &log).await;
    running.shutdown().await.expect("shutdown");
}

/// 300 在回滚的事务里发布，301 在提交的事务里发布；`connection` 开在 Task 存储所在的库上。
pub(super) async fn within_runs_after_commit_only(
    app: &AppCtx,
    connection: &sea_orm::DatabaseConnection,
    log: &FsPath,
) {
    let rolled_back = connection.begin_write().await.expect("begin");
    insert(&rolled_back, 300).await;
    app.emit(Shipped { n: 300 })
        .within(&rolled_back)
        .await
        .expect("emit inside the transaction");
    rolled_back.rollback().await.expect("rollback");

    let committed = connection.begin_write().await.expect("begin");
    insert(&committed, 301).await;
    app.emit(Shipped { n: 301 })
        .within(&committed)
        .await
        .expect("emit inside the transaction");
    committed.commit().await.expect("commit");

    // 提交的那次已执行，说明回滚的那次早已轮到却不存在。
    wait_for(log, "both subscribers run after the commit", |log| {
        count(log, "visible", 301) == 1 && count(log, "everywhere-visible", 301) == 1
    })
    .await;
    for kind in ["missing", "everywhere-missing"] {
        assert_eq!(count(log, kind, 301), 0, "{kind}: it ran before the commit");
    }
    for kind in [
        "visible",
        "missing",
        "everywhere-visible",
        "everywhere-missing",
    ] {
        assert_eq!(count(log, kind, 300), 0, "{kind}: it ran after a rollback");
    }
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
