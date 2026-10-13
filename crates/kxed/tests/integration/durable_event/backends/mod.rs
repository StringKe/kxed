//! 同一组 durable 场景跑在真实库轮次给的 Task 存储上：`sql` 只读 `KXED_TEST_TASK_DATABASE_URL`，`redis` 只读
//! `KXED_TEST_TASK_REDIS_URL`，轮次两个变量都会设，所以 `event-durable` 按后端用名字选其中一族；缺变量时用例失败。
//! `outage` 停掉存储容器再启动，只在轮次的单独一步里运行。

mod outage;
mod redis;
mod sql;

use super::{app_with, config_at, count, fail_mailer, use_log, wait_for, Audited, Storage};
use kxed::event::EmitError;
use kxed::prelude::*;
use kxed::task::TaskSubmitError;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn storage(variable: &str) -> Storage {
    let url = std::env::var(variable)
        .unwrap_or_else(|_| panic!("{variable} must select the Task storage of this round"));
    Storage {
        url,
        namespace: Some(unique_name()),
    }
}

/// 只含字母、数字与 `_`：同一个串既是 Task namespace，也是业务表名。nextest 每个用例一个进程，pid 加时刻不会重复。
fn unique_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after the epoch")
        .as_nanos();
    format!("durable_{}_{nanos}", std::process::id())
}

/// 进程内启动的应用与它的投递日志；临时目录随用例结束删除。
struct Started {
    running: kxed::app::Running,
    log: PathBuf,
    _directory: tempfile::TempDir,
}

async fn start(storage: &Storage) -> Started {
    start_with(config_at(storage, None)).await
}

async fn start_with(loader: ConfigLoader) -> Started {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let running = app_with(loader)
        .start()
        .await
        .expect("start on the round's Task storage");
    Started {
        running,
        log,
        _directory: directory,
    }
}

/// 订阅者两次返回 503 后成功：投递按退避重试到成功，另一个订阅者只执行一次。
async fn a_failed_delivery_is_retried(storage: Storage) {
    fail_mailer(2);
    let started = start(&storage).await;
    started
        .running
        .app()
        .emit(Audited { n: 7 })
        .await
        .expect("emit");
    wait_for(
        &started.log,
        "the mailer succeeds after two failures",
        |log| count(log, "mailer", 7) == 1,
    )
    .await;
    assert_eq!(count(&started.log, "mailer-failed", 7), 2);
    assert_eq!(count(&started.log, "ledger", 7), 1);
    started.running.shutdown().await.expect("shutdown");
}

/// 同一 key 同一内容重发不再接纳，同一 key 换内容是 `IdempotencyConflict`，不带 key 的两次是两个事件。
async fn a_keyed_resend_is_delivered_once(storage: Storage) {
    let started = start(&storage).await;
    let app = started.running.app();
    for _ in 0..2 {
        app.emit(Audited { n: 20 })
            .key("order-20")
            .await
            .expect("a resend with the same key and content is accepted");
    }
    let conflict = app
        .emit(Audited { n: 21 })
        .key("order-20")
        .await
        .expect_err("the same key with other content conflicts");
    assert!(
        matches!(
            conflict,
            EmitError::Submit(TaskSubmitError::IdempotencyConflict)
        ),
        "{conflict:?}"
    );
    app.emit(Audited { n: 22 }).await.expect("emit");
    app.emit(Audited { n: 22 }).await.expect("emit");
    // 之后发出的 22 两次都执行完时，20 若多接纳了一次也早已轮到。
    wait_for(&started.log, "every admitted delivery runs", |log| {
        count(log, "ledger", 22) == 2 && count(log, "mailer", 22) == 2
    })
    .await;
    for subscriber in ["ledger", "mailer"] {
        assert_eq!(count(&started.log, subscriber, 20), 1, "{subscriber} 20");
        assert_eq!(count(&started.log, subscriber, 21), 0, "{subscriber} 21");
    }
    started.running.shutdown().await.expect("shutdown");
}
