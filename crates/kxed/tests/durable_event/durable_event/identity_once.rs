//! 同一次 `emit(..).within(&txn)` 的多条投递记录共用一次库身份比对：提交链里的每条记录各查一次时这里会数出多次。

use super::{app, sqlite_url};
use kxed::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[event]
pub struct Counted {
    pub n: u64,
}

#[on(Counted, durable)]
async fn counted_ledger(_event: Counted) {}

#[on(Counted, durable)]
async fn counted_mailer(_event: Counted) {}

#[on(Counted, durable)]
async fn counted_search(_event: Counted) {}

/// 三个 durable 订阅者加一条提交后派发记录，共四条接纳；调用方连接上的库身份查询只有一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_within_emit_checks_the_database_identity_once() {
    let directory = tempfile::tempdir().expect("tempdir");
    let db = directory.path().join("tasks.sqlite");
    let running = app(&db, None).start().await.expect("start");
    let mut connection = sea_orm::Database::connect(sqlite_url(&db))
        .await
        .expect("connect");
    let identity_checks = Arc::new(AtomicUsize::new(0));
    let counted = identity_checks.clone();
    connection.set_metric_callback(move |info| {
        if info.statement.sql.contains("pragma_database_list") {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    let transaction = connection.begin_write().await.expect("begin");
    running
        .app()
        .emit(Counted { n: 1 })
        .within(&transaction)
        .await
        .expect("emit inside the transaction");
    transaction.commit().await.expect("commit");
    assert_eq!(identity_checks.load(Ordering::SeqCst), 1);
    running.shutdown().await.expect("shutdown");
}
