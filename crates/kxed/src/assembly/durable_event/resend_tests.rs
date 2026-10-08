//! 两个 durable 订阅者时，部分接纳后以同一 key 重发只补投其余订阅者；事务内带 key 的发布整笔重做也只投递一次。

use super::emit::{prepare, submit_each};
use super::keyed_tests::runtime;
use super::{AppCtxDurableEvents, EmitDurableError};
use crate::{event, on, App, AppCtx, AppErr, IdempotencyKey, InstanceTrigger};
use crate::{TaskService, TaskSubmitError};
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::TaskId;
use sea_orm::{SqliteTransactionMode, TransactionOptions, TransactionTrait};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

static DELIVERED: Mutex<Vec<(&'static str, u64)>> = Mutex::new(Vec::new());

fn log() -> MutexGuard<'static, Vec<(&'static str, u64)>> {
    DELIVERED.lock().expect("delivery log")
}

#[event]
struct Paired {
    n: u64,
}

#[on(Paired, durable)]
async fn paired_audit(event: Paired) -> Result<(), AppErr> {
    log().push(("audit", event.n));
    Ok(())
}

#[on(Paired, durable)]
async fn paired_mail(event: Paired) -> Result<(), AppErr> {
    log().push(("mail", event.n));
    Ok(())
}

fn count(subscriber: &str, n: u64) -> usize {
    log()
        .iter()
        .filter(|(seen, value)| *seen == subscriber && *value == n)
        .count()
}

async fn wait_for_both(n: u64) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while count("audit", n) == 0 || count("mail", n) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("both subscribers of {n} run; delivered: {:?}", *log()));
}

/// 不经发布入口直接提交同一组投递：同 key 时存储按幂等键返回已接纳的那条 Task。
async fn admitted_ids(app: &AppCtx, event: &Paired, key: &IdempotencyKey) -> Vec<(String, TaskId)> {
    let (service, deliveries) = prepare(app, event, Some(key)).expect("prepare");
    let service: &TaskService = &service;
    let mut ids = Vec::new();
    for (task, options) in deliveries {
        let handler = task.handler.clone();
        let handle = service
            .submit(task, InstanceTrigger::Now, options)
            .await
            .expect("admit");
        ids.push((handler, handle.id()));
    }
    ids
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_keyed_resend_after_partial_admission_admits_only_the_rest() {
    let directory = tempfile::tempdir().expect("tempdir");
    let running = App::new()
        .runtime_config(runtime(&directory.path().join("tasks.sqlite")))
        .start()
        .await
        .expect("start");
    let app = running.app();
    let order = IdempotencyKey::new("order-partial").expect("key");
    let event = Paired { n: 1 };

    let (service, deliveries) = prepare(app, &event, Some(&order)).expect("prepare");
    assert_eq!(deliveries.len(), 2, "two durable subscribers");
    let service: &TaskService = &service;
    let first = Mutex::new(None);
    let mut calls = 0;
    let error = submit_each(deliveries, |task, options| {
        calls += 1;
        let (call, first) = (calls, &first);
        async move {
            if call > 1 {
                return Err(TaskSubmitError::Closed);
            }
            let handler = task.handler.clone();
            let handle = service.submit(task, InstanceTrigger::Now, options).await?;
            *first.lock().expect("first") = Some((handler, handle.id()));
            Ok(())
        }
    })
    .await
    .expect_err("the second subscriber is not admitted");
    let first = first.into_inner().expect("first");
    let (first_handler, first_id) = first.expect("one subscriber is admitted");
    let EmitDurableError::PartiallyAdmitted { admitted, .. } = &error else {
        panic!("expected PartiallyAdmitted, got {error:?}");
    };
    assert_eq!(admitted, std::slice::from_ref(&first_handler));

    app.emit_durable_with_key(order.clone(), Paired { n: 1 })
        .await
        .expect("a resend with the same key admits the rest");
    wait_for_both(1).await;
    assert_eq!(count("audit", 1), 1);
    assert_eq!(count("mail", 1), 1);

    let ids = admitted_ids(app, &event, &order).await;
    let reused = ids
        .iter()
        .find(|(handler, _)| *handler == first_handler)
        .map(|(_, id)| *id);
    assert_eq!(
        reused,
        Some(first_id),
        "the admitted subscriber keeps its first Task"
    );
    running.shutdown().await.expect("shutdown");
}

async fn begin_immediate(connection: &sea_orm::DatabaseConnection) -> sea_orm::DatabaseTransaction {
    connection
        .begin_with_options(TransactionOptions {
            sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        })
        .await
        .expect("begin immediate")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_redone_keyed_transaction_delivers_once() {
    let directory = tempfile::tempdir().expect("tempdir");
    let db = directory.path().join("tasks.sqlite");
    let running = App::new()
        .runtime_config(runtime(&db))
        .start()
        .await
        .expect("start");
    let app = running.app();
    let url = format!("sqlite://{}?mode=rwc", db.display());
    let connection = sea_orm::Database::connect(url).await.expect("connect");
    let order = IdempotencyKey::new("order-in-txn").expect("key");

    let rolled_back = begin_immediate(&connection).await;
    app.emit_durable_in_with_key(&rolled_back, order.clone(), Paired { n: 2 })
        .await
        .expect("emit inside the transaction");
    rolled_back.rollback().await.expect("rollback");

    for round in ["first commit", "redo after an unknown commit"] {
        let transaction = begin_immediate(&connection).await;
        app.emit_durable_in_with_key(&transaction, order.clone(), Paired { n: 2 })
            .await
            .unwrap_or_else(|error| panic!("{round}: {error}"));
        transaction.commit().await.expect("commit");
    }

    app.emit_durable(Paired { n: 3 }).await.expect("emit");
    // 之后提交的事件已经执行完，redo 若多建了记录也早已轮到。
    wait_for_both(3).await;
    wait_for_both(2).await;
    assert_eq!(count("audit", 2), 1);
    assert_eq!(count("mail", 2), 1);
    running.shutdown().await.expect("shutdown");
}
