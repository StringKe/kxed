//! PostgreSQL、MySQL 与 TiDB 作 Task 存储：投递、重试、按键去重、事务内发布与多进程只执行一次。

use super::super::after_commit::{insert, shipments_at, within_runs_after_commit_only, Shipped};
use super::super::processes::{
    crashed_delivery_runs_after_restart, each_subscriber_runs_once, Shared,
};
use super::super::{count, wait_for};
use super::outage::{
    storage_outage_ends_in_503_or_504_and_a_keyed_resend_delivers_once, Container,
};
use super::{a_failed_delivery_is_retried, a_keyed_resend_is_delivered_once, start, Storage};
use kxed::prelude::*;
use sea_orm::ConnectionTrait;

fn sql() -> Storage {
    super::storage("KXED_TEST_TASK_DATABASE_URL")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_DATABASE_URL from cargo xtask services rounds --sql <pg|mysql|tidb> --only event-durable"]
async fn a_failed_delivery_is_retried_until_the_subscriber_succeeds() {
    a_failed_delivery_is_retried(sql()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_DATABASE_URL from cargo xtask services rounds --sql <pg|mysql|tidb> --only event-durable"]
async fn a_repeated_key_is_delivered_once() {
    a_keyed_resend_is_delivered_once(sql()).await;
}

/// 业务表与 Task 记录在同一个库：回滚不留投递，提交后缺省与 `every_process` 订阅者读得到同一事务写入的行。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_DATABASE_URL from cargo xtask services rounds --sql <pg|mysql|tidb> --only event-durable"]
async fn within_runs_every_subscriber_after_commit_and_never_after_rollback() {
    let storage = sql();
    let table = storage
        .namespace
        .clone()
        .expect("round storage has a namespace");
    let started = start(&storage).await;
    let connection = shipments_at(&storage.url, &table).await;
    within_runs_after_commit_only(started.running.app(), &connection, &started.log).await;
    drop_table(&connection, &table).await;
    started.running.shutdown().await.expect("shutdown");
}

/// 带 key 的事务内发布在提交结果不明时整笔重做，提交后派发只执行一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_DATABASE_URL from cargo xtask services rounds --sql <pg|mysql|tidb> --only event-durable"]
async fn a_redone_keyed_transaction_delivers_once() {
    let storage = sql();
    let table = storage
        .namespace
        .clone()
        .expect("round storage has a namespace");
    let started = start(&storage).await;
    let app = started.running.app();
    let connection = shipments_at(&storage.url, &table).await;
    for (n, round) in [
        (Some(700), "first commit"),
        (None, "redo after an unknown commit"),
    ] {
        let transaction = connection.begin_write().await.expect("begin");
        if let Some(n) = n {
            insert(&transaction, n).await;
        }
        app.emit(Shipped { n: 700 })
            .key("shipment-700")
            .within(&transaction)
            .await
            .unwrap_or_else(|error| panic!("{round}: {error}"));
        transaction.commit().await.expect("commit");
    }
    let sentinel = connection.begin_write().await.expect("begin");
    insert(&sentinel, 701).await;
    app.emit(Shipped { n: 701 })
        .within(&sentinel)
        .await
        .expect("emit the sentinel");
    sentinel.commit().await.expect("commit");
    // 之后提交的哨兵派发完时，700 若多接纳了一条派发记录也早已轮到。
    wait_for(
        &started.log,
        "the redone event and the sentinel run",
        |log| {
            ["visible", "everywhere-visible"]
                .iter()
                .all(|kind| count(log, kind, 700) >= 1 && count(log, kind, 701) == 1)
        },
    )
    .await;
    for kind in ["visible", "everywhere-visible"] {
        assert_eq!(
            count(&started.log, kind, 700),
            1,
            "{kind}: the redo ran again"
        );
    }
    drop_table(&connection, &table).await;
    started.running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_DATABASE_URL from cargo xtask services rounds --sql <pg|mysql|tidb> --only event-durable"]
async fn two_processes_sharing_storage_run_each_durable_subscriber_once() {
    each_subscriber_runs_once(&Shared::on(sql())).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_DATABASE_URL from cargo xtask services rounds --sql <pg|mysql|tidb> --only event-durable"]
async fn a_delivery_interrupted_by_a_crash_runs_after_restart() {
    crashed_delivery_runs_after_restart(&Shared::on(sql())).await;
}

/// 停掉轮次的数据库容器；TiDB 轮次没有容器变量，轮次命令不选这条。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_TASK_DATABASE_URL and KXED_TEST_TASK_DATABASE_CONTAINER from cargo xtask services rounds --sql <pg|mysql|tidb> --only event-durable"]
async fn outage_ends_in_503_or_504_and_a_keyed_resend_delivers_once() {
    let container = Container::from_env("KXED_TEST_TASK_DATABASE_CONTAINER");
    storage_outage_ends_in_503_or_504_and_a_keyed_resend_delivers_once(sql(), container).await;
}

async fn drop_table(connection: &sea_orm::DatabaseConnection, table: &str) {
    connection
        .execute_unprepared(&format!("DROP TABLE {table}"))
        .await
        .expect("drop the business table");
}
