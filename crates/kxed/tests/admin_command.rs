//! `App::run_command` 与服务进程共用一份带集群设置的部署配置和 SQLite Task 存储：命令期间登记的 Task 与 Cron
//! 都不执行，也不写服务进程的地址文件；随后启动的服务进程执行它们，证明这些记录一直可以领取。

use kxed::prelude::*;
use kxed::{
    CronOccurrenceCursor, InstanceTrigger, ResultReadError, RuntimeConfig, TaskHandle, TaskOutcome,
    TaskService, TaskSpec, TaskStatus,
};
use kxed_core::testing::EVENT_LIMIT;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static PENDING_RUNS: AtomicU64 = AtomicU64::new(0);
static TICKS: AtomicU64 = AtomicU64::new(0);
static DECLARED_TICKS: AtomicU64 = AtomicU64::new(0);

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Pending;

impl NormalTask for Pending {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        PENDING_RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Tick;

impl NormalTask for Tick {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        TICKS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Declared;

impl NormalTask for Declared {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        DECLARED_TICKS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

fn addr_file(directory: &Path) -> PathBuf {
    directory.join("addr.json")
}

/// 服务进程的部署配置；`clustered` 再加上 seeds 与集群规模，管理命令必须把它们改写成单进程。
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
async fn settled<T: TaskSpec>(handle: &TaskHandle<T>) -> kxed::TaskResult<T> {
    use kxed::task::storage::TaskStoreError;
    loop {
        match handle.result().await {
            Err(ResultReadError::Storage(
                TaskStoreError::Unavailable | TaskStoreError::Overloaded,
            )) => {
                kxed::tokio::time::sleep(Duration::from_millis(10)).await;
            }
            result => return result,
        }
    }
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_admin_command_leaves_tasks_and_crons_to_the_service_process() {
    let directory = tempfile::tempdir().unwrap();
    let (task_id, schedule_id) = App::new()
        .without_logging()
        .cron(Declared, every_second(), TaskOptions::default())
        .run_command(deployment(directory.path(), true), |ctx| async move {
            let service = ctx.require_state::<TaskService>()?;
            let pending = service
                .submit(Pending, InstanceTrigger::Now, TaskOptions::default())
                .await?;
            let cron = service
                .schedule_cron(Tick, every_second(), TaskOptions::default())
                .await?;
            // 跨过两个 Cron 秒边界与多轮存储轮询；执行面没关时这段时间里 Task 已被领取、Cron 已触发。
            kxed::tokio::time::sleep(Duration::from_millis(2500)).await;
            assert_eq!(pending.status().await?, TaskStatus::Queued);
            let fired = cron.occurrences(CronOccurrenceCursor::Start, 8).await?;
            assert!(
                fired.is_empty(),
                "the admin command fired a Cron occurrence"
            );
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>((pending.id(), cron.id()))
        })
        .await
        .unwrap();
    assert_eq!(PENDING_RUNS.load(Ordering::SeqCst), 0);
    assert_eq!(TICKS.load(Ordering::SeqCst), 0);
    assert!(
        !addr_file(directory.path()).exists(),
        "the admin command wrote the service address file"
    );

    let config =
        RuntimeConfig::from_repository(deployment(directory.path(), false).load().unwrap())
            .unwrap();
    let running = App::new().runtime_config(config).start().await.unwrap();
    assert!(
        addr_file(directory.path()).exists(),
        "the service process writes its address file when ready"
    );
    let service = running.state::<TaskService>().unwrap();
    let pending = service.lookup::<Pending>(task_id).await.unwrap();
    let outcome = kxed::tokio::time::timeout(EVENT_LIMIT, settled(&pending))
        .await
        .expect("the service process runs the queued task")
        .unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(())),
        "{outcome:?}"
    );
    assert_eq!(PENDING_RUNS.load(Ordering::SeqCst), 1);
    let ticking = async {
        while TICKS.load(Ordering::SeqCst) < 2 {
            kxed::tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    kxed::tokio::time::timeout(EVENT_LIMIT, ticking)
        .await
        .expect("the service process fires the Cron scheduled by the admin command");
    assert_eq!(
        DECLARED_TICKS.load(Ordering::SeqCst),
        0,
        "App::cron declared on the admin command was scheduled"
    );
    let cron = service.lookup_schedule::<Tick>(schedule_id).await.unwrap();
    cron.cancel().await.unwrap();
    running.shutdown().await.unwrap();
}

const CHECK_CASE: &str = "KXED_TEST_ADMIN_CHECK_CASE";
const CHECK_DIRECTORY: &str = "KXED_TEST_ADMIN_CHECK_DIRECTORY";

/// 子进程以 `KXED_CONFIG_CHECK=1` 重跑本用例并按 `CHECK_CASE` 选配置：预检打印报告后直接结束进程，退出码就是结论。
#[kxed::tokio::test]
async fn the_check_variable_reports_the_rewritten_configuration_without_running_the_command() {
    if let Ok(case) = std::env::var(CHECK_CASE) {
        let directory = PathBuf::from(std::env::var(CHECK_DIRECTORY).unwrap());
        let loader = deployment(&directory, true);
        let loader = match case.as_str() {
            "valid" => loader,
            "unloadable" => loader
                .with_override("server.http.max_body_bytes", "many")
                .unwrap(),
            "invalid" => loader
                .with_override("fabric.allow_process_local", vec!["caches"])
                .unwrap(),
            other => panic!("unknown case {other}"),
        };
        let result = App::new()
            .without_logging()
            .run_command(loader, |_| async {
                Err::<(), _>("the check ran the command".into())
            })
            .await;
        panic!("KXED_CONFIG_CHECK must exit before startup, got {result:?}");
    }
    let directory = tempfile::tempdir().unwrap();
    for (case, expected) in [("valid", 0), ("unloadable", 78), ("invalid", 78)] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "the_check_variable_reports_the_rewritten_configuration_without_running_the_command", "--nocapture"])
            .current_dir(directory.path())
            .env(kxed::CONFIG_CHECK_VARIABLE, "1")
            .env(CHECK_CASE, case)
            .env(CHECK_DIRECTORY, directory.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let status = if expected == 0 { "PASS" } else { "FAIL" };
        assert!(
            stdout.contains(&format!("config check: {status}")),
            "{case}: {stdout}"
        );
        assert_eq!(output.status.code(), Some(expected), "{case}: {stdout}");
    }
    assert!(
        !directory.path().join("tasks.sqlite").exists(),
        "the check must not open the task database"
    );
}
