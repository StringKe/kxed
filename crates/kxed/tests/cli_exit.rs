#![cfg(feature = "testing")]
//! 命令进程的退出码与错误文案：命令体的错误原文到得了命令行，框架的类别不看 code 文本，
//! 破坏性命令先校验参数再要求确认，做到一半被打断或停机收尾失败时结果照常输出。本文件没有 Task 声明，Task 存储不打开。

use kxed::command::Record;
use kxed::config::{ConfigError, ConfigLoader};
use kxed::plugin::{Plugin, PluginError, PluginResult, PluginStop};
use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use kxed::testing::CommandOutcome;

const MISSING_FILE: &str = "/nonexistent/kxed-cli-exit/orders.csv";
const INTERNAL_DETAIL: &str = "ledger backend refused the export at 10.0.0.7";

/// 按参数给出一种结局，退出码用例逐个核对。
#[derive(Command)]
#[command(name = "exit outcome")]
struct Outcome {
    /// 结局的名字
    kind: String,
}

impl Command for Outcome {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        outcome(&self.kind)
    }
}

/// 离线档的同一组结局。
#[derive(Command)]
#[command(name = "exit offline", offline)]
struct OfflineOutcome {
    /// 结局的名字
    kind: String,
}

impl Command for OfflineOutcome {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        if self.kind == "plugin-state" {
            ctx.require_state::<std::sync::atomic::AtomicBool>()?;
        }
        outcome(&self.kind)
    }
}

fn outcome(kind: &str) -> Result<Output, AppErr> {
    match kind {
        "ok" => Ok(Record::new().field("done", true).into()),
        "internal" => Err(AppErr::internal(INTERNAL_DETAIL)),
        "io" => {
            std::fs::read(MISSING_FILE)?;
            Ok(Output::None)
        }
        "config" => Err(ConfigError::Unavailable.into()),
        "panic" => panic!("the command body gave up"),
        "unavailable" => Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "the ledger is closed",
        )),
        "business-panic" => {
            Err(AppErr::new(StatusCode::CONFLICT, "market panic").with_code("panic"))
        }
        "business-usage" => Err(AppErr::new(StatusCode::CONFLICT, "over usage").with_code("usage")),
        "interrupted" => {
            let finished = Output::from(Record::new().field("done", 2_usize));
            let cause = AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "the ledger went away");
            Ok(finished.interrupted(cause))
        }
        other => Err(usage_error(format!("unknown outcome {other}"))),
    }
}

/// 破坏性命令：要么给订单号，要么 `--all`。
#[derive(Command)]
#[command(name = "exit wipe", destructive)]
struct Wipe {
    #[arg(required_unless = "all", help = "Orders to wipe")]
    orders: Vec<u64>,
    #[arg(conflicts_with = "orders", help = "Wipe every order")]
    all: bool,
}

impl Command for Wipe {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        let wiped = if self.all { 0 } else { self.orders.len() };
        Ok(Record::new().field("wiped", wiped).into())
    }
}

/// 停机时报错的 plugin：命令体已经成功，收尾才失败。
struct FailingShutdown;

impl Plugin for FailingShutdown {
    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        Err(PluginError::message("the ledger flush failed"))
    }
}

fn app() -> App {
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .expect("override");
    App::new().without_logging().config(loader)
}

async fn call(argv: &[&str]) -> CommandOutcome {
    app().call(argv.iter().copied()).await
}

fn error_of(outcome: &CommandOutcome) -> Value {
    let document: Value = serde_json::from_str(outcome.stderr.trim()).unwrap_or_else(|error| {
        panic!(
            "stderr is not one JSON document ({error}): {}",
            outcome.stderr
        )
    });
    document["error"].clone()
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn each_kind_of_failure_has_its_exit_code_and_shows_its_cause() {
    let cases: [(&str, u8, &str); 7] = [
        ("internal", 1, INTERNAL_DETAIL),
        ("io", 1, "No such file"),
        ("config", 78, "config repository is unavailable"),
        ("panic", 70, "command \"exit outcome\" panicked"),
        ("unavailable", 69, "the ledger is closed"),
        ("business-panic", 1, "market panic"),
        ("business-usage", 1, "over usage"),
    ];
    for (kind, code, shown) in cases {
        let text = call(&["exit", "outcome", kind]).await;
        assert_eq!(text.code, code, "{kind}: {}", text.stderr);
        assert!(text.stdout.is_empty(), "{kind}: {}", text.stdout);
        assert!(
            text.stderr.starts_with("error: ") && text.stderr.contains(shown),
            "{kind}: {}",
            text.stderr
        );
        assert!(
            !text.stderr.contains("internal error"),
            "{kind} hides its cause: {}",
            text.stderr
        );

        let json = call(&["exit", "outcome", kind, "--json"]).await;
        assert_eq!(json.code, code, "{kind}: {}", json.stderr);
        let error = error_of(&json);
        assert_eq!(error["exit"], code, "{kind}: {error}");
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|message| message.contains(shown)),
            "{kind}: {error}"
        );
    }
    let unknown = call(&["exit", "outcome", "nonsense"]).await;
    assert_eq!(unknown.code, 64, "{}", unknown.stderr);
    let json = call(&["exit", "outcome", "business-panic", "--json"]).await;
    assert_eq!(
        error_of(&json)["code"],
        "panic",
        "the business code is shown as it is"
    );
    let done = call(&["exit", "outcome", "ok", "--json"]).await;
    assert_eq!(
        (done.code, done.stderr.as_str()),
        (0, ""),
        "{}",
        done.stdout
    );
}

/// 命令体成功、停机收尾失败：结果照常在 stdout，stderr 说明命令已经执行，退出码 1。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_shutdown_failure_after_success_keeps_the_result_and_says_it_ran() {
    let outcome = app()
        .plugin(FailingShutdown)
        .call(["exit", "outcome", "ok", "--json"])
        .await;
    assert_eq!(outcome.code, 1, "{}\n{}", outcome.stdout, outcome.stderr);
    let result: Value = serde_json::from_str(&outcome.stdout).expect("the result is written");
    assert_eq!(result["done"], true, "{result}");
    let error = error_of(&outcome);
    let message = error["message"].as_str().expect("message");
    assert!(message.contains("completed"), "{message}");
    assert!(message.contains("the ledger flush failed"), "{message}");
    assert!(message.contains("do not run it again"), "{message}");

    let failed = app()
        .plugin(FailingShutdown)
        .call(["exit", "outcome", "unavailable"])
        .await;
    assert_eq!(
        failed.code, 69,
        "the command's own error wins: {}",
        failed.stderr
    );
    assert!(
        failed.stderr.contains("the ledger is closed"),
        "{}",
        failed.stderr
    );
}

/// 做到一半被一个错误打断：已完成的部分照常在 stdout，随后报告那个错误并按它退出，两档命令相同。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_interrupted_command_prints_what_it_finished_and_exits_by_the_error() {
    for tier in ["outcome", "offline"] {
        let outcome = call(&["exit", tier, "interrupted", "--json"]).await;
        assert_eq!(outcome.code, 69, "{tier}: {}", outcome.stderr);
        let finished: Value =
            serde_json::from_str(&outcome.stdout).expect("the finished part is written");
        assert_eq!(finished["done"], 2, "{tier}: {finished}");
        let message = error_of(&outcome)["message"].to_string();
        assert!(
            message.contains("the ledger went away"),
            "{tier}: {message}"
        );
    }
}

/// 离线命令里要 plugin 的能力：报错指向 `offline` 标记，而不是让人去注册 state 或等服务恢复。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_offline_command_that_needs_plugins_is_told_to_drop_offline() {
    let state = call(&["exit", "offline", "plugin-state"]).await;
    assert_eq!(state.code, 1, "{}", state.stderr);
    assert!(
        state.stderr.contains("declared offline"),
        "{}",
        state.stderr
    );
    assert!(
        !state.stderr.contains("App::new().provide"),
        "{}",
        state.stderr
    );

    let unavailable = call(&["exit", "offline", "unavailable"]).await;
    assert_eq!(unavailable.code, 69, "{}", unavailable.stderr);
    assert!(
        unavailable
            .stderr
            .contains("note: \"exit offline\" is an offline command"),
        "{}",
        unavailable.stderr
    );
    let json = call(&["exit", "offline", "unavailable", "--json"]).await;
    let message = error_of(&json)["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        message.contains("the ledger is closed") && message.contains("offline command"),
        "{message}"
    );

    let booted = call(&["exit", "outcome", "unavailable"]).await;
    assert!(
        !booted.stderr.contains("offline command"),
        "{}",
        booted.stderr
    );
}

/// 参数组合先于确认校验：缺了「订单号或 --all」是用法错误，不会先要求 `--force`。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_destructive_command_checks_its_arguments_before_asking() {
    let neither = call(&["exit", "wipe"]).await;
    assert_eq!(neither.code, 64, "{}", neither.stderr);
    assert!(
        !neither.stderr.contains("is destructive"),
        "{}",
        neither.stderr
    );
    let both = call(&["exit", "wipe", "7", "--all", "--force"]).await;
    assert_eq!(both.code, 64, "{}", both.stderr);

    let unconfirmed = call(&["exit", "wipe", "--all"]).await;
    assert_eq!(unconfirmed.code, 64, "{}", unconfirmed.stderr);
    assert!(
        unconfirmed.stderr.contains("is destructive; pass --force"),
        "{}",
        unconfirmed.stderr
    );
    let forced = call(&["exit", "wipe", "7", "8", "--force", "--json"]).await;
    assert_eq!(forced.code, 0, "{}", forced.stderr);
    let wiped: Value = serde_json::from_str(&forced.stdout).expect("result");
    assert_eq!(wiped["wiped"], 2, "{wiped}");
}

/// 没有与服务进程共享的 Task 存储时，读命令与写命令同一结论：以 69 拒绝，不输出一张空表。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn task_commands_refuse_a_storage_that_serving_processes_do_not_share() {
    for argv in [
        &["task", "list"][..],
        &["task", "dead", "list"][..],
        &["task", "dead", "purge", "--all", "--force"][..],
        &["cron", "list"][..],
        &["cron", "run", "nightly"][..],
        &["stat"][..],
    ] {
        let outcome = call(argv).await;
        assert_eq!(outcome.code, 69, "{argv:?}: {}", outcome.stderr);
        assert!(outcome.stdout.is_empty(), "{argv:?}: {}", outcome.stdout);
        assert!(
            outcome
                .stderr
                .contains("Task storage is not open in this process"),
            "{argv:?}: {}",
            outcome.stderr
        );
    }
    let about = call(&["about", "--json"]).await;
    let about: Value = serde_json::from_str(&about.stdout).expect("about is one document");
    assert_eq!(
        about["task_storage"], "not opened",
        "about agrees with the commands: {about}"
    );
}
