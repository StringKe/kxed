#![cfg(feature = "testing")]
//! 命令进程里的 `emit`：缺省与 `every_process` 订阅者不在命令进程里执行，这样的发布与推送、广播一样被拒绝并说明改法；
//! durable 订阅者照常接纳，记录进共享 Task 存储，由服务进程执行。没有订阅者的事件照常接纳。
//! 带 `.within(..)` 的发布随事务提交，由服务进程派发给全部订阅者。

use kxed::config::ConfigRepository;
use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use kxed::tokio::sync::Notify;
use kxed_core::testing::EVENT_LIMIT;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

static HEARD: AtomicU64 = AtomicU64::new(0);
static ARCHIVED: AtomicU64 = AtomicU64::new(0);
/// durable 订阅者执行时通知一次；`notify_one` 留下许可，等待方晚到也收得到。
static ARCHIVED_ONCE: Notify = Notify::const_new();
/// `Committed` 的 durable 与 `every_process` 订阅者各自的执行次数与通知。
static COMMITTED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static COMMITTED_ONCE: [Notify; 2] = [Notify::const_new(), Notify::const_new()];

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

/// 只经 `.within(..)` 发布：两类订阅者各有自己的计数，与上面几个事件的断言互不影响。
#[event]
struct Committed;

#[on(Committed, durable)]
async fn settle_committed(_: Committed) {
    COMMITTED[0].fetch_add(1, Ordering::SeqCst);
    COMMITTED_ONCE[0].notify_one();
}

#[on(Committed, every_process)]
async fn refresh_committed(_: Committed) {
    COMMITTED[1].fetch_add(1, Ordering::SeqCst);
    COMMITTED_ONCE[1].notify_one();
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
            "within" => within_a_transaction(ctx).await?,
            other => return Err(usage_error(format!("unknown event {other}"))),
        }
        Ok(Output::None)
    }
}

/// 事务开在 Task 存储所在的库上，发布随它提交。
async fn within_a_transaction(ctx: &AppCtx) -> Result<(), AppErr> {
    let repository = ctx.require_state::<ConfigRepository>()?;
    let url: String = repository.get("tasks.storage.url")?;
    let connection = sea_orm::Database::connect(url)
        .await
        .map_err(AppErr::internal)?;
    let transaction = connection.begin_write().await.map_err(AppErr::internal)?;
    ctx.emit(Committed).within(&transaction).await?;
    transaction.commit().await.map_err(AppErr::internal)?;
    connection.close().await.map_err(AppErr::internal)
}

/// 数出「命令进程只执行了 durable 订阅者」的 warn。
#[derive(Clone, Default)]
struct SkippedWarnings(Arc<AtomicU64>);

struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl Subscriber for SkippedWarnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::WARN
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut message = Message(String::new());
        event.record(&mut message);
        if message.0.contains("ran only the durable subscribers") {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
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

/// 没有订阅者的事件照常接纳。与 durable 混合订阅时命令成功并写一条 warn 说明哪些订阅者没有执行：
/// durable 记录由随后启动的服务进程执行，`every_process` 订阅者在命令进程里不执行，服务进程也不会补跑。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_boot_command_admits_only_the_durable_subscribers_of_an_event() {
    let directory = tempfile::tempdir().unwrap();
    for (kind, warned) in [("unheard", 0), ("durable", 1)] {
        let warnings = SkippedWarnings::default();
        // 命令体在本线程上执行，线程级 subscriber 看得到它写的 warn。
        let subscriber = tracing::subscriber::set_default(warnings.clone());
        kxed_core::testing::pin_callsite_interest();
        let outcome = App::new()
            .without_logging()
            .config(deployment(directory.path()))
            .call(["emission", "publish", kind])
            .await;
        drop(subscriber);
        assert_eq!(outcome.code, 0, "{kind}: {}", outcome.stderr);
        assert_eq!(warnings.0.load(Ordering::SeqCst), warned, "{kind}");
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

/// 报错给出的改法成立：带 `.within(..)` 的发布随事务提交，命令进程里一个订阅者都不执行，
/// 随后启动的服务进程把 durable 与 `every_process` 订阅者各执行一次。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_emit_within_a_transaction_reaches_every_subscriber_through_a_serving_process() {
    let directory = tempfile::tempdir().unwrap();
    let outcome = App::new()
        .without_logging()
        .config(deployment(directory.path()))
        .call(["emission", "publish", "within"])
        .await;
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    let runs = || {
        COMMITTED
            .each_ref()
            .map(|count| count.load(Ordering::SeqCst))
    };
    assert_eq!(runs(), [0, 0], "nothing runs in the command process");

    let running = App::new()
        .config(deployment(directory.path()))
        .start()
        .await
        .unwrap();
    for (subscriber, once) in ["durable", "every_process"].iter().zip(&COMMITTED_ONCE) {
        kxed::tokio::time::timeout(EVENT_LIMIT, once.notified())
            .await
            .unwrap_or_else(|_| panic!("the serving process runs the {subscriber} subscriber"));
    }
    assert_eq!(runs(), [1, 1]);
    running.shutdown().await.unwrap();
}
