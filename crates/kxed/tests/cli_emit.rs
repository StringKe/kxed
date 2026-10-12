#![cfg(feature = "testing")]
//! 命令进程里的 `emit`：缺省与 `every_process` 订阅者不在命令进程里执行，这样的发布与推送、广播一样被拒绝并说明改法；
//! durable 订阅者照常接纳，记录进共享 Task 存储，由服务进程执行。没有订阅者的事件照常接纳。

use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use kxed::tokio::sync::Notify;
use kxed_core::testing::EVENT_LIMIT;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static HEARD: AtomicU64 = AtomicU64::new(0);
static ARCHIVED: AtomicU64 = AtomicU64::new(0);
/// durable 订阅者执行时通知一次；`notify_one` 留下许可，等待方晚到也收得到。
static ARCHIVED_ONCE: Notify = Notify::const_new();

#[event]
struct Unheard;

#[event]
struct Flushed;

#[on(Flushed, every_process)]
async fn flush(_: Flushed) {
    HEARD.fetch_add(1, Ordering::SeqCst);
}

#[event]
struct Greeted;

#[on(Greeted)]
async fn greet(_: Greeted) {
    HEARD.fetch_add(1, Ordering::SeqCst);
}

#[event]
struct Archived;

#[on(Archived, durable)]
async fn archive(_: Archived) {
    ARCHIVED.fetch_add(1, Ordering::SeqCst);
    ARCHIVED_ONCE.notify_one();
}

#[on(Archived, every_process)]
async fn reindex(_: Archived) {
    HEARD.fetch_add(1, Ordering::SeqCst);
}

/// 发布一个事件，错误原样经 `?` 传出。
#[derive(Command)]
#[command(name = "emission publish")]
struct Publish {
    /// 事件的种类
    kind: String,
}

impl Command for Publish {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        match self.kind.as_str() {
            "every-process" => ctx.emit(Flushed).await?,
            "default" => ctx.emit(Greeted).await?,
            "unheard" => ctx.emit(Unheard).await?,
            "durable" => ctx.emit(Archived).await?,
            other => return Err(usage_error(format!("unknown event {other}"))),
        }
        Ok(Output::None)
    }
}

/// 命令进程与服务进程共用的部署配置：durable 记录要进同一份 SQLite Task 存储。
fn deployment(directory: &Path) -> ConfigLoader {
    let tasks = directory.join("tasks.sqlite");
    ConfigLoader::testing()
        .with_override(
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        )
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .expect("deployment overrides")
}

/// 有缺省或 `every_process` 订阅者的发布以 69 结束，code 与推送、广播被拒时相同，stderr 说明是命令进程拒绝了它以及改法；
/// 订阅者没有在命令进程里执行。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_boot_command_refuses_to_emit_to_default_and_every_process_subscribers() {
    let directory = tempfile::tempdir().unwrap();
    for kind in ["every-process", "default"] {
        let outcome = App::new()
            .without_logging()
            .config(deployment(directory.path()))
            .call(["emission", "publish", kind, "--json"])
            .await;
        assert_eq!(outcome.code, 69, "{kind}: {}", outcome.stderr);
        assert!(outcome.stdout.is_empty(), "{kind}: {}", outcome.stdout);
        let document: Value = serde_json::from_str(outcome.stderr.trim())
            .unwrap_or_else(|error| panic!("{kind}: {error}: {}", outcome.stderr));
        let error = &document["error"];
        assert_eq!(error["code"], "closed", "{kind}: {error}");
        let message = error["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("runs in a command process") && message.contains(".within(..)"),
            "{kind}: {message}"
        );
    }
    assert_eq!(HEARD.load(Ordering::SeqCst), 0);
}

/// 没有订阅者的事件照常接纳。与 durable 混合订阅时命令成功：durable 记录由随后启动的服务进程执行，
/// `every_process` 订阅者在命令进程里不执行，服务进程也不会补跑。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_boot_command_admits_only_the_durable_subscribers_of_an_event() {
    let directory = tempfile::tempdir().unwrap();
    for kind in ["unheard", "durable"] {
        let outcome = App::new()
            .without_logging()
            .config(deployment(directory.path()))
            .call(["emission", "publish", kind])
            .await;
        assert_eq!(outcome.code, 0, "{kind}: {}", outcome.stderr);
    }
    assert_eq!(ARCHIVED.load(Ordering::SeqCst), 0);

    let running = App::new()
        .config(deployment(directory.path()))
        .start()
        .await
        .unwrap();
    kxed::tokio::time::timeout(EVENT_LIMIT, ARCHIVED_ONCE.notified())
        .await
        .expect("the service process runs the durable subscriber");
    assert_eq!(ARCHIVED.load(Ordering::SeqCst), 1);
    running.shutdown().await.unwrap();
    assert_eq!(HEARD.load(Ordering::SeqCst), 0);
}
