//! Redis 与 Valkey 作 Task 存储：投递、重试、按键去重与多进程只执行一次；`.within(..)` 返回 `TransactionUnsupported`。

use super::super::processes::{
    crashed_delivery_runs_after_restart, each_subscriber_runs_once, Shared,
};
use super::super::{count, wait_for, Audited};
use super::outage::{
    storage_outage_ends_in_503_or_504_and_a_keyed_resend_delivers_once, Container,
};
use super::{a_failed_delivery_is_retried, a_keyed_resend_is_delivered_once, start, Storage};
use kxed::event::EmitError;
use kxed::prelude::*;

fn kv() -> Storage {
    super::storage("KXED_TEST_TASK_REDIS_URL")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_REDIS_URL from cargo xtask services rounds --kv <redis|valkey> --only event-durable"]
async fn a_failed_delivery_is_retried_until_the_subscriber_succeeds() {
    a_failed_delivery_is_retried(kv()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_REDIS_URL from cargo xtask services rounds --kv <redis|valkey> --only event-durable"]
async fn a_repeated_key_is_delivered_once() {
    a_keyed_resend_is_delivered_once(kv()).await;
}

/// Redis 存储不能加入调用方的 SQL 事务：发布返回 500 `event_transaction_unsupported`，事务提交后也没有投递。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_REDIS_URL from cargo xtask services rounds --kv <redis|valkey> --only event-durable"]
async fn within_is_unsupported_and_delivers_nothing() {
    let started = start(&kv()).await;
    let app = started.running.app();
    let connection = sea_orm::Database::connect("sqlite::memory:")
        .await
        .expect("connect");
    let transaction = connection.begin_write().await.expect("begin");
    let error = app
        .emit(Audited { n: 30 })
        .within(&transaction)
        .await
        .expect_err("Redis storage cannot join the caller transaction");
    assert!(
        matches!(error, EmitError::TransactionUnsupported),
        "{error:?}"
    );
    let response = AppErr::from(error);
    assert_eq!(response.status(), 500);
    assert_eq!(response.code(), Some("event_transaction_unsupported"));
    transaction.commit().await.expect("commit");

    app.emit(Audited { n: 31 }).await.expect("emit");
    // 之后发出的 31 执行完时，30 若留下了投递记录也早已轮到。
    wait_for(
        &started.log,
        "the delivery after the refused emit runs",
        |log| count(log, "ledger", 31) == 1 && count(log, "mailer", 31) == 1,
    )
    .await;
    assert_eq!(count(&started.log, "ledger", 30), 0);
    assert_eq!(count(&started.log, "mailer", 30), 0);
    started.running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_REDIS_URL from cargo xtask services rounds --kv <redis|valkey> --only event-durable"]
async fn two_processes_sharing_storage_run_each_durable_subscriber_once() {
    each_subscriber_runs_once(&Shared::on(kv())).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_REDIS_URL from cargo xtask services rounds --kv <redis|valkey> --only event-durable"]
async fn a_delivery_interrupted_by_a_crash_runs_after_restart() {
    crashed_delivery_runs_after_restart(&Shared::on(kv())).await;
}

/// 停掉轮次的 `task` profile 容器（`kxed-task-test-redis` 或 `kxed-task-test-valkey`）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_REDIS_URL and KXED_TEST_TASK_REDIS_CONTAINER from cargo xtask services rounds --kv <redis|valkey> --only event-durable"]
async fn outage_ends_in_503_or_504_and_a_keyed_resend_delivers_once() {
    let container = Container::from_env("KXED_TEST_TASK_REDIS_CONTAINER");
    storage_outage_ends_in_503_or_504_and_a_keyed_resend_delivers_once(kv(), container).await;
}
