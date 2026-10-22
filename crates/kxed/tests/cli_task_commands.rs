#![cfg(feature = "testing")]
//! Task 运维命令经 `App::call` 的退出码：命令进程与服务进程共用同一个 SQLite Task 存储，记录由本文件的命令写入。

use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use kxed::testing::{CommandOutcome, UNTESTED_LEASE};
use std::path::Path;

#[derive(Serialize, Deserialize)]
struct Parked;

#[task(name = "cli.parked", max_input = 64, max_result = 64)]
impl NormalTask for Parked {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

/// 提交几条延迟到测试结束之后的 Task，留在存储里不被执行。
#[derive(Command)]
#[command(name = "seed parked")]
struct SeedParked {
    /// 条数
    count: u32,
}

impl Command for SeedParked {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        for _ in 0..self.count {
            ctx.submit(Parked).after(UNTESTED_LEASE).await?;
        }
        Ok(Output::None)
    }
}

async fn call(directory: &Path, argv: &[&str]) -> CommandOutcome {
    let tasks = directory.join("tasks.sqlite");
    let loader = ConfigLoader::testing()
        .with_override(
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        )
        .unwrap();
    App::new()
        .without_logging()
        .config(loader)
        .call(argv.iter().copied())
        .await
}

fn json(outcome: &CommandOutcome) -> Value {
    serde_json::from_str(&outcome.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}\n{}", outcome.stdout, outcome.stderr))
}

/// `--max` 等于积压时以 0 退出，低于积压时照常输出同一张表并以 1 退出；不带 `--name` 是用法错误。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn task_list_max_exits_one_above_the_threshold_and_needs_a_name() {
    let directory = tempfile::tempdir().unwrap();
    let seeded = call(directory.path(), &["seed", "parked", "2"]).await;
    assert_eq!(seeded.code, 0, "{}", seeded.stderr);

    let within = call(
        directory.path(),
        &[
            "task",
            "list",
            "--name",
            "cli.parked",
            "--max",
            "2",
            "--json",
        ],
    )
    .await;
    assert_eq!(within.code, 0, "{}", within.stderr);
    let rows = json(&within);
    assert_eq!(rows[0]["unfinished"], 2, "{rows}");

    let above = call(
        directory.path(),
        &[
            "task",
            "list",
            "--name",
            "cli.parked",
            "--max",
            "1",
            "--json",
        ],
    )
    .await;
    assert_eq!(above.code, 1, "{}", above.stderr);
    assert_eq!(json(&above), rows);

    let text = call(
        directory.path(),
        &["task", "list", "--name", "cli.parked", "--max", "1"],
    )
    .await;
    assert_eq!(text.code, 1, "{}", text.stderr);
    assert!(text.stdout.contains("cli.parked"), "{}", text.stdout);
    assert!(text.stderr.contains("more than --max 1"), "{}", text.stderr);

    let unnamed = call(directory.path(), &["task", "list", "--max", "1"]).await;
    assert_eq!(unnamed.code, 64, "{}", unnamed.stderr);
    assert!(unnamed.stdout.is_empty(), "{}", unnamed.stdout);
}
