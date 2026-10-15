//! 带 `.within` 的发布：调用方 key 在同一事务里重发只接纳一次；不带 key 时派生键不先读回同键记录。

use super::super::AppCtxEvents;
use super::keyed::runtime;
use crate::{event, on, App, AppCtx, AppErr};
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::storage::BeginWrite as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

static DELIVERED: Mutex<Vec<(&'static str, u64)>> = Mutex::new(Vec::new());

fn log() -> MutexGuard<'static, Vec<(&'static str, u64)>> {
    DELIVERED.lock().expect("delivery log")
}

#[event]
struct Ledgered {
    n: u64,
}

#[on(Ledgered, durable)]
async fn ledgered_audit(event: Ledgered) -> Result<(), AppErr> {
    log().push(("audit", event.n));
    Ok(())
}

#[on(Ledgered, durable)]
async fn ledgered_mail(event: Ledgered) -> Result<(), AppErr> {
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

/// 调用方连接上读 Task 表的语句条数；库身份查询读的是 `pragma_database_list`，不计入。
fn task_reads(connection: &mut sea_orm::DatabaseConnection) -> Arc<AtomicUsize> {
    let reads = Arc::new(AtomicUsize::new(0));
    let counted = reads.clone();
    connection.set_metric_callback(move |info| {
        let sql = info.statement.sql.trim_start();
        if sql.starts_with("SELECT") && sql.contains("kxed_task_records") {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    reads
}

async fn task_records(transaction: &sea_orm::DatabaseTransaction) -> i64 {
    use sea_orm::ConnectionTrait as _;
    let count = sea_orm::Statement::from_string(
        sea_orm::DbBackend::Sqlite,
        "SELECT COUNT(*) AS records FROM kxed_task_records",
    );
    transaction
        .query_one_raw(count)
        .await
        .expect("count task records")
        .expect("one row")
        .try_get::<i64>("", "records")
        .expect("records column")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_key_repeated_inside_one_transaction_is_admitted_once() {
    let directory = tempfile::tempdir().expect("tempdir");
    let db = directory.path().join("tasks.sqlite");
    let running = App::new()
        .config(runtime(&db))
        .start()
        .await
        .expect("start");
    let app: &AppCtx = running.as_ref();
    let url = format!("sqlite://{}?mode=rwc", db.display());
    let mut connection = sea_orm::Database::connect(url).await.expect("connect");
    let reads = task_reads(&mut connection);

    let transaction = connection.begin_write().await.expect("begin");
    app.emit(Ledgered { n: 1 })
        .within(&transaction)
        .await
        .expect("unkeyed emit inside the transaction");
    assert_eq!(
        reads.load(Ordering::SeqCst),
        0,
        "derived keys are not read back"
    );
    let unkeyed = task_records(&transaction).await;
    let counted = reads.load(Ordering::SeqCst);
    let keyed = || app.emit(Ledgered { n: 2 }).key("ledger-twice");
    keyed()
        .within(&transaction)
        .await
        .expect("first keyed emit");
    assert!(
        reads.load(Ordering::SeqCst) > counted,
        "a caller key is read back before insert"
    );
    let first = task_records(&transaction).await;
    assert!(first > unkeyed, "the first keyed emit writes its records");
    keyed()
        .within(&transaction)
        .await
        .expect("same key again in the same transaction");
    assert_eq!(
        task_records(&transaction).await,
        first,
        "the repeated key adds no task record"
    );
    transaction.commit().await.expect("commit");

    wait_for_both(2).await;
    wait_for_both(1).await;
    assert_eq!(count("audit", 2), 1);
    assert_eq!(count("mail", 2), 1);
    running.shutdown().await.expect("shutdown");
}
