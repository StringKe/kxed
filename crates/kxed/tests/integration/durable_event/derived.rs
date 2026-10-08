use super::{app, count, record, use_log, wait_for, EVENT_LIMIT};
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::{task, DeadLetterQuery, NormalTask, TaskCtx, TaskOptions, TaskService};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[event]
pub struct Ordered {
    pub n: u64,
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Receipt {
    n: u64,
}

impl NormalTask for Receipt {
    async fn run(self, _: &TaskCtx) -> std::result::Result<(), String> {
        record("receipt", self.n);
        Ok(())
    }
}

/// outbox 写法：持久订阅只执行一次，从里面提交 Task 不会按进程数放大。
#[on(Ordered, durable)]
async fn send_receipt(ctx: &AppCtx, event: Ordered) -> std::result::Result<(), AppErr> {
    ctx.submit(Receipt { n: event.n }, TaskOptions::default())
        .await?;
    Ok(())
}

#[on(Ordered, durable)]
async fn reject_order(event: Ordered) -> std::result::Result<(), AppErr> {
    record("rejected", event.n);
    Err(AppErr::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "order was deleted",
    ))
}

#[derive(Debug, kxed::CallFailure)]
enum LedgerError {
    #[call_failure(code = "ledger_closed", status = 500, message = "ledger is closed")]
    Closed,
}

/// derive 转来的 500 记下了 `Settled`，与 `AppErr::internal` 不同，不重试。
#[on(Ordered, durable)]
async fn close_ledger(event: Ordered) -> std::result::Result<(), AppErr> {
    record("ledger-closed", event.n);
    Err(LedgerError::Closed.into())
}

static FLAKY_FAILED: AtomicBool = AtomicBool::new(false);

/// 没有记录分类的 500 多是瞬时故障，例如 SMTP 超时经 `?` 变成的 `AppErr::internal`。
#[on(Ordered, durable)]
async fn flaky_mailer(event: Ordered) -> std::result::Result<(), AppErr> {
    if !FLAKY_FAILED.swap(true, Ordering::SeqCst) {
        record("flaky-failed", event.n);
        return Err(AppErr::internal("smtp timed out"));
    }
    record("flaky", event.n);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_durable_subscriber_derives_a_task_and_a_settled_error_is_not_retried() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let running = app(&directory.path().join("tasks.sqlite"), None)
        .start()
        .await
        .expect("start");
    running
        .app()
        .emit_durable(Ordered { n: 3 })
        .await
        .expect("emit");

    wait_for(&log, "the Task submitted by the subscriber runs", |log| {
        count(log, "receipt", 3) == 1
    })
    .await;
    wait_for(&log, "the unclassified 500 is retried", |log| {
        count(log, "flaky-failed", 3) == 1 && count(log, "flaky", 3) == 1
    })
    .await;

    // 死信只在最后一次尝试之后写入；此时只执行过一次，说明 Settled 没有重试。
    let service = running.state::<TaskService>().expect("TaskService");
    let query = DeadLetterQuery {
        identity: Some("kxed.event.durable".to_owned()),
        ..DeadLetterQuery::default()
    };
    tokio::time::timeout(EVENT_LIMIT, async {
        while service
            .dead_letters(query.clone())
            .await
            .expect("dead letters")
            .letters
            .len()
            < 2
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("both settled deliveries reach the dead letters");
    assert_eq!(count(&log, "rejected", 3), 1);
    assert_eq!(count(&log, "ledger-closed", 3), 1);
    running.shutdown().await.expect("shutdown");
}
