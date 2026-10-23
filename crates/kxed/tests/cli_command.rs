#![cfg(feature = "testing")]
//! 启动档命令与服务进程共用一份带集群设置的部署配置和 SQLite Task 存储：命令期间登记的 Task 与 Cron
//! 都不执行，也不写服务进程的地址文件；推送、广播、Resident 调用与 `#[dispatch]` 被拒绝并说明改法，
//! 在线查询只看到命令进程自己；随后启动的服务进程执行这些记录。

use kxed::command::Record;
use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use kxed::task::{
    CronOccurrenceCursor, CronScheduleId, ResultReadError, TaskHandle, TaskId, TaskOutputError,
    TaskService, TaskSpec,
};
use kxed_core::testing::EVENT_LIMIT;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static PENDING_RUNS: AtomicU64 = AtomicU64::new(0);
static TICKS: AtomicU64 = AtomicU64::new(0);
static DECLARED_TICKS: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct Pending;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Pending {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        PENDING_RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Tick;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Tick {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        TICKS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Declared;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Declared {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        DECLARED_TICKS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[event]
struct Notice;

struct Room;

#[kxed::resident(
    name = "kxed.tests.cli.room",
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "1m"
)]
impl Resident for Room {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(Room)
    }
}

#[derive(Serialize, Deserialize)]
struct Enter;

#[handles]
impl Handles<Enter> for Room {
    type Reply = u32;

    async fn handle(&mut self, _: Enter, _ctx: &ResidentCtx) -> Result<u32, String> {
        Ok(1)
    }
}

#[dispatch]
async fn double(_ctx: &kxed::AppCtx, value: u64) -> std::result::Result<u64, AppErr> {
    Ok(value * 2)
}

/// 依赖连接或集群视图的四种出站调用，错误原样经 `?` 传出。
#[derive(Command)]
#[command(name = "isolation call")]
struct IsolationCall {
    /// 调用的种类
    kind: String,
}

impl Command for IsolationCall {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        match self.kind.as_str() {
            "push" => {
                ctx.push("someone", Notice).await?;
            }
            "broadcast" => ctx.broadcast("site", Notice).await?,
            "resident" => {
                ctx.resident::<Room>("lobby").call(Enter).await?;
            }
            "dispatch" => {
                double(ctx, 21).await?;
            }
            other => return Err(usage_error(format!("unknown call {other}"))),
        }
        Ok(Output::None)
    }
}

fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

/// 提交一条 Task、登记一个 Cron，再跨过两个 Cron 秒边界与多轮存储轮询，报告这段时间里命令进程看到的一切。
#[derive(Command)]
#[command(name = "isolation probe")]
struct IsolationProbe {}

impl Command for IsolationProbe {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let pending = ctx.submit(Pending).await?;
        let cron = ctx.schedule_cron(every_second(), Tick).await?;
        // 被测的是按秒边界触发的 Cron：没有触发只能在本机时钟越过两个边界之后断言，负载只会让窗口更长。
        kxed::tokio::time::sleep(Duration::from_millis(2500)).await;
        let status = pending.status().await?;
        let fired = cron.occurrences(CronOccurrenceCursor::Start, 8).await?;
        Ok(Record::new()
            .field("task_id", pending.id().to_string())
            .field("schedule_id", cron.id().to_string())
            .field("status", status.to_string())
            .field("fired", fired.len())
            .field("online", ctx.is_online("someone"))
            .field("online_count", ctx.online_count())
            .into())
    }
}

/// 连着做三次在线查询，报告看到的在线人数。
#[derive(Command)]
#[command(name = "isolation online")]
struct IsolationOnline {}

impl Command for IsolationOnline {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let someone = ctx.is_online("someone");
        let again = ctx.is_online("someone-else");
        Ok(Output::text(format!(
            "{} {someone} {again}",
            ctx.online_count()
        )))
    }
}

fn addr_file(directory: &Path) -> PathBuf {
    directory.join("addr.json")
}

/// 服务进程的部署配置；`clustered` 再加上 seeds 与集群规模，命令进程必须把它们改写成单进程。
fn deployment(directory: &Path, clustered: bool) -> ConfigLoader {
    let tasks = directory.join("tasks.sqlite");
    let mut loader = ConfigLoader::testing();
    for (key, value) in [
        (
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        ),
        ("server.http.bind", "127.0.0.1:0".to_owned()),
        (
            "server.addr_file",
            addr_file(directory).display().to_string(),
        ),
    ] {
        loader = loader.with_override(key, value).unwrap();
    }
    if clustered {
        loader = loader
            .with_override("fabric.seeds", vec!["127.0.0.1:9"])
            .unwrap()
            .with_override("fabric.placement.expected_nodes", 3)
            .unwrap();
    }
    loader
}

/// 单次读取超时返回的 `Unavailable` 与等连接超时的 `Overloaded` 按合同重读。
async fn settled<T: TaskSpec>(
    handle: &TaskHandle<T>,
) -> Result<T::Output, TaskOutputError<T::Error>> {
    use kxed::task::storage::TaskStoreError;
    loop {
        match handle.output().await {
            Err(TaskOutputError::Read(ResultReadError::Storage(
                TaskStoreError::Unavailable | TaskStoreError::Overloaded,
            ))) => {
                kxed::tokio::time::sleep(Duration::from_millis(10)).await;
            }
            result => return result,
        }
    }
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_boot_command_leaves_tasks_and_crons_to_the_service_process() {
    let directory = tempfile::tempdir().unwrap();
    let outcome = App::new()
        .without_logging()
        .config(deployment(directory.path(), true))
        .cron(every_second(), Declared)
        .call(["isolation", "probe", "--json"])
        .await;
    assert_eq!(outcome.code, 0, "{}\n{}", outcome.stdout, outcome.stderr);
    let probe: Value = serde_json::from_str(&outcome.stdout).unwrap();
    assert_eq!(
        probe["status"], "queued",
        "the command process claimed the task: {probe}"
    );
    assert_eq!(
        probe["fired"], 0,
        "the command process fired a Cron occurrence: {probe}"
    );
    assert_eq!(probe["online"], false, "{probe}");
    assert_eq!(probe["online_count"], 0, "{probe}");
    let task_id: TaskId = probe["task_id"].as_str().unwrap().parse().unwrap();
    let schedule_id: CronScheduleId = probe["schedule_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(PENDING_RUNS.load(Ordering::SeqCst), 0);
    assert_eq!(TICKS.load(Ordering::SeqCst), 0);
    assert!(
        !addr_file(directory.path()).exists(),
        "the command wrote the service address file"
    );

    let running = App::new()
        .config(deployment(directory.path(), false))
        .start()
        .await
        .unwrap();
    assert!(
        addr_file(directory.path()).exists(),
        "the service process writes its address file when ready"
    );
    let service = running.state::<TaskService>().unwrap();
    let pending = service.lookup_task::<Pending>(task_id).await.unwrap();
    let output = kxed::tokio::time::timeout(EVENT_LIMIT, settled(&pending))
        .await
        .expect("the service process runs the queued task");
    assert_eq!(output, Ok(()));
    assert_eq!(PENDING_RUNS.load(Ordering::SeqCst), 1);
    let ticking = async {
        while TICKS.load(Ordering::SeqCst) < 2 {
            kxed::tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    kxed::tokio::time::timeout(EVENT_LIMIT, ticking)
        .await
        .expect("the service process fires the Cron scheduled by the command");
    assert_eq!(
        DECLARED_TICKS.load(Ordering::SeqCst),
        0,
        "App::cron declared on the command process was scheduled"
    );
    let cron = service.lookup_cron::<Tick>(schedule_id).await.unwrap();
    cron.cancel().await.unwrap();
    running.shutdown().await.unwrap();
}

/// 命令进程没有连接、不承载 Resident、不在集群里：这四种调用立即以 69 结束并给出各自的 code，
/// stderr 说明是命令进程拒绝了它们以及改法，不把「没人收到」报成成功。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_boot_command_refuses_calls_that_need_connections_or_the_cluster() {
    let directory = tempfile::tempdir().unwrap();
    for (kind, code) in [
        ("push", "closed"),
        ("broadcast", "closed"),
        ("resident", "resident_closed"),
        ("dispatch", "dispatch_no_executor"),
    ] {
        let outcome = App::new()
            .without_logging()
            .config(deployment(directory.path(), true))
            .call(["isolation", "call", kind, "--json"])
            .await;
        assert_eq!(outcome.code, 69, "{kind}: {}", outcome.stderr);
        assert!(outcome.stdout.is_empty(), "{kind}: {}", outcome.stdout);
        let document: Value = serde_json::from_str(outcome.stderr.trim())
            .unwrap_or_else(|error| panic!("{kind}: {error}: {}", outcome.stderr));
        let error = &document["error"];
        assert_eq!(error["code"], code, "{kind}: {error}");
        let message = error["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("runs in a command process") && message.contains("submit a Task"),
            "{kind}: {message}"
        );
    }
}

/// 在线查询在命令进程里照常返回无人在线，stderr 只写一行 note 说明它只看到命令进程自己。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn online_queries_in_a_boot_command_return_nobody_and_say_why_once() {
    let directory = tempfile::tempdir().unwrap();
    let outcome = App::new()
        .without_logging()
        .config(deployment(directory.path(), true))
        .call(["isolation", "online"])
        .await;
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    assert_eq!(outcome.stdout.trim(), "0 false false");
    let note = "online queries in a command process, which has no client connections";
    assert_eq!(
        outcome.stderr.matches(note).count(),
        1,
        "{}",
        outcome.stderr
    );
}
