use super::{app, count, fail_mailer, sqlite_url, use_log, wait_for, Audited};
use kxed::prelude::*;
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rolled_back_transaction_leaves_no_delivery() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let db = directory.path().join("tasks.sqlite");
    let running = app(&db, None).start().await.expect("start");
    let connection = sea_orm::Database::connect(sqlite_url(&db))
        .await
        .expect("connect");

    let rolled_back = connection.begin_write().await.expect("begin");
    running
        .app()
        .emit(Audited { n: 100 })
        .within(&rolled_back)
        .await
        .expect("emit inside the transaction");
    rolled_back.rollback().await.expect("rollback");

    let committed = connection.begin_write().await.expect("begin");
    running
        .app()
        .emit(Audited { n: 101 })
        .within(&committed)
        .await
        .expect("emit inside the transaction");
    committed.commit().await.expect("commit");

    // 提交的那次投递完成，说明回滚的那次早已轮到却不存在。
    wait_for(&log, "the committed delivery runs", |log| {
        count(log, "ledger", 101) == 1 && count(log, "mailer", 101) == 1
    })
    .await;
    assert_eq!(count(&log, "ledger", 100), 0);
    assert_eq!(count(&log, "mailer", 100), 0);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_delivery_is_retried_until_the_subscriber_succeeds() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    fail_mailer(2);
    let running = app(&directory.path().join("tasks.sqlite"), None)
        .start()
        .await
        .expect("start");
    running.app().emit(Audited { n: 7 }).await.expect("emit");

    wait_for(&log, "the mailer succeeds after two failures", |log| {
        count(log, "mailer", 7) == 1
    })
    .await;
    assert_eq!(count(&log, "mailer-failed", 7), 2);
    assert_eq!(count(&log, "ledger", 7), 1);
    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn memory_task_mode_requires_durable_storage() {
    let mut running = kxed::testing::PluginHarness::new()
        .plugin(kxed_task::TaskPlugin::new(
            kxed_task::TaskSettings::default(),
        ))
        .boot()
        .await
        .expect("boot");
    let error = running
        .app()
        .emit(Audited { n: 1 })
        .await
        .expect_err("memory mode cannot keep a durable delivery");
    assert!(
        matches!(error, kxed::event::EmitError::DurableStorageRequired),
        "{error}"
    );
    running.shutdown().await.expect("shutdown");
}

/// 应用自建 `SqlTaskStore` 经 `App::task_store` 注入时，`.within(&txn)` 与按 `tasks.storage.url` 自建的存储一样能加入事务。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_injected_sql_store_joins_the_caller_transaction() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let db = directory.path().join("tasks.sqlite");
    let config = kxed::task::storage::SqlTaskStoreConfig {
        url: sqlite_url(&db).into(),
        ..Default::default()
    };
    let store = kxed::task::storage::SqlTaskStore::connect(&config)
        .await
        .expect("connect store");
    let running = app(&db, None)
        .task_store(Arc::new(store))
        .start()
        .await
        .expect("start");
    let connection = sea_orm::Database::connect(sqlite_url(&db))
        .await
        .expect("connect");
    let transaction = connection.begin_write().await.expect("begin");
    running
        .app()
        .emit(Audited { n: 200 })
        .within(&transaction)
        .await
        .expect("the injected SQL store joins the transaction");
    transaction.commit().await.expect("commit");
    wait_for(&log, "the committed delivery runs", |log| {
        count(log, "ledger", 200) == 1 && count(log, "mailer", 200) == 1
    })
    .await;
    running.shutdown().await.expect("shutdown");
}

static WRAPPED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct CountAttempts;

impl kxed::task::TaskMiddleware for CountAttempts {
    fn handle<'a>(
        &'a self,
        _ctx: &'a TaskCtx,
        next: kxed::task::TaskNext<'a>,
    ) -> kxed::task::TaskFuture<'a, std::result::Result<(), AppErr>> {
        WRAPPED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        next.run()
    }
}

/// `#[on(E, durable)]` 的投递是框架自己的 Task，应用登记的 Task 中间件不包它。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn durable_delivery_skips_app_task_middleware() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let running = app(&directory.path().join("tasks.sqlite"), None)
        .task_middleware(CountAttempts)
        .start()
        .await
        .expect("start");
    running.app().emit(Audited { n: 900 }).await.expect("emit");
    wait_for(&log, "both subscribers run", |log| {
        count(log, "ledger", 900) == 1 && count(log, "mailer", 900) == 1
    })
    .await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(WRAPPED.load(std::sync::atomic::Ordering::SeqCst), 0);
}
