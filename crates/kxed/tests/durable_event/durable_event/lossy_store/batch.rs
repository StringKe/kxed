use super::super::{app, count, sqlite_url, use_log, wait_for, Audited};
use super::{LossyStore, FORWARD, REFUSE, UNSUPPORTED};
use kxed::event::EmitError;
use kxed::prelude::*;
use kxed::task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStore, TaskStoreError};
use kxed::task::TaskSubmitError;
use std::sync::Arc;

async fn running_on(
    directory: &std::path::Path,
    answer: u8,
) -> (kxed::app::Running, Arc<LossyStore>) {
    let db = directory.join("tasks.sqlite");
    let config = SqlTaskStoreConfig::default().with_url(sqlite_url(&db));
    let inner = SqlTaskStore::connect(&config).await.expect("connect store");
    let store = Arc::new(LossyStore::new(inner));
    store.answer_batches(answer);
    let running = app(&db, None)
        .task_store(store.clone())
        .start()
        .await
        .expect("start");
    (running, store)
}

/// 整批被存储拒绝时一个订阅者的记录都没有写入，错误是单条的 `Submit` 分类而不是 `PartiallyAdmitted`；同一个 key 重发后每个订阅者各执行一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_batch_admits_no_subscriber_and_the_resend_runs_each_once() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let (running, store) = running_on(directory.path(), REFUSE).await;

    let refused = running
        .app()
        .emit(Audited { n: 810 })
        .key("batch-810")
        .await
        .expect_err("the store refuses the batch");
    assert!(
        matches!(
            refused,
            EmitError::Submit(TaskSubmitError::Storage(TaskStoreError::Overloaded))
        ),
        "{refused:?}"
    );
    let left = store
        .inner
        .unfinished_named("kxed.event.durable".into(), 16)
        .await;
    assert!(left.expect("list").is_empty(), "a record was admitted");

    store.answer_batches(FORWARD);
    running
        .app()
        .emit(Audited { n: 810 })
        .key("batch-810")
        .await
        .expect("resend");
    wait_for(&log, "both subscribers run after the resend", |log| {
        count(log, "ledger", 810) == 1 && count(log, "mailer", 810) == 1
    })
    .await;
    running.shutdown().await.expect("shutdown");
}

/// 存储不支持整批接纳时退回逐条接纳，每个订阅者照常各执行一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_store_without_batch_admission_still_delivers_to_every_subscriber() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let (running, _store) = running_on(directory.path(), UNSUPPORTED).await;

    running.app().emit(Audited { n: 811 }).await.expect("emit");
    wait_for(&log, "both subscribers run", |log| {
        count(log, "ledger", 811) == 1 && count(log, "mailer", 811) == 1
    })
    .await;
    running.shutdown().await.expect("shutdown");
}
