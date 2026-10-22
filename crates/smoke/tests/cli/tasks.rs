//! `task list`、`task show`、`task cancel` 读写服务进程共用的存储；命令进程不监听、不入网。

use crate::service::Service;
use crate::support::{cli, cli_with, row_where, rows, Workdir, TASK};
use kxed::prelude::*;
use kxed::serde_json::Value;
use kxed::testing::UNTESTED_LEASE;

const RETIRED_TASK: &str = "smoke.retired";

/// kxed-smoke 里没有这个声明：由测试进程写进共用存储，模拟改名后遗留在存储里的旧名字。
#[derive(Serialize, Deserialize)]
struct RetiredSmokeTask;

#[task(name = "smoke.retired")]
impl NormalTask for RetiredSmokeTask {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

/// 在测试进程的命令进程里提交，测试进程自己也不领取这条 Task。
#[derive(Command)]
#[command(name = "seed retired")]
struct SeedRetired {}

impl Command for SeedRetired {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let handle = ctx.submit(RetiredSmokeTask).after(UNTESTED_LEASE).await?;
        Ok(Output::text(handle.id().to_string()))
    }
}

fn seed_retired(work: &Workdir) {
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", work.tasks_url())
        .expect("tasks.storage.url override");
    let runtime = kxed::tokio::runtime::Runtime::new().expect("runtime");
    let outcome = runtime.block_on(
        App::new()
            .without_logging()
            .config(loader)
            .call(["seed", "retired"]),
    );
    assert_eq!(outcome.code, 0, "{}\n{}", outcome.stdout, outcome.stderr);
}

fn task_list(work: &Workdir, extra: &[&str]) -> Value {
    let mut args = vec!["task", "list", "--json"];
    args.extend_from_slice(extra);
    let listed = cli(work, &args);
    listed.expect_code(0);
    listed.json()
}

fn scheduled(listed: &Value) -> u64 {
    let settle = row_where(listed, "name", TASK).expect("Settle is listed");
    settle["scheduled"].as_u64().expect("scheduled count")
}

#[test]
fn task_list_counts_backlog_per_declaration_and_marks_undeclared_names() {
    let work = Workdir::create();
    let service = Service::start(&work, &[], &[]);
    let before = scheduled(&task_list(&work, &[]));
    service.settle_later(1);
    service.settle_later(2);
    seed_retired(&work);

    let listed = task_list(&work, &[]);
    assert_eq!(scheduled(&listed), before + 2, "{listed}");
    let settle = row_where(&listed, "name", TASK).expect("Settle is listed");
    assert_ne!(settle["mode"], "undeclared", "{listed}");
    let retired = row_where(&listed, "name", RETIRED_TASK).expect("the stored name is listed");
    assert_eq!(retired["mode"], "undeclared", "{listed}");
    assert_eq!(retired["scheduled"], 1, "{listed}");

    let only = task_list(&work, &["--name", TASK]);
    assert_eq!(rows(&only).len(), 1, "{only}");
    let mistyped = cli(&work, &["task", "list", "--name", "Setle"]);
    mistyped.expect_code(64);
    assert!(mistyped.stderr.contains(TASK), "{mistyped}");
    assert_eq!(service.settled(), 0, "a deferred Task ran early");
    service.stop();
}

#[test]
fn task_show_and_cancel_work_by_id_and_reject_a_malformed_id() {
    let work = Workdir::create();
    let service = Service::start(&work, &[], &[]);
    let id = service.settle_later(7);

    let shown = cli(&work, &["task", "show", &id, "--json"]);
    shown.expect_code(0);
    let shown = shown.json();
    assert_eq!(shown["id"], id.as_str(), "{shown}");
    assert_eq!(shown["name"], TASK, "{shown}");
    assert_eq!(shown["status"], "scheduled", "{shown}");

    let cancelled = cli(&work, &["task", "cancel", &id, "--force", "--json"]);
    cancelled.expect_code(0);
    let outcome = cancelled.json();
    assert_eq!(outcome["id"], id.as_str(), "{cancelled}");
    assert_eq!(outcome["cancelled"], true, "{cancelled}");
    assert_eq!(outcome["status"], "cancelled", "{cancelled}");
    let shown = cli(&work, &["task", "show", &id, "--json"]);
    shown.expect_code(0);
    assert_eq!(shown.json()["status"], "cancelled", "{shown}");
    let again = cli(&work, &["task", "cancel", &id, "--force"]);
    again.expect_code(0);
    assert!(again.stdout.contains("cancelled"), "{again}");

    let malformed = cli(&work, &["task", "show", "not-an-id"]);
    malformed.expect_code(64);
    assert!(malformed.stderr.contains("not-an-id"), "{malformed}");
    service.stop();
}

/// 集群部署配置下启动档命令照样结束：不等 quorum、不写服务的地址文件；它提交的 Task 留给服务进程执行。
#[test]
fn a_boot_command_under_cluster_settings_neither_listens_nor_joins() {
    let work = Workdir::create();
    let clustered = [
        ("KXED__FABRIC__SEEDS", "127.0.0.1:9"),
        ("KXED__FABRIC__PLACEMENT__EXPECTED_NODES", "3"),
    ];
    let submitted = cli_with(&work, &["smoke", "settle", "5", "--json"], &clustered);
    submitted.expect_code(0);
    let id = submitted.json()["task_id"]
        .as_str()
        .unwrap_or_else(|| panic!("{submitted}"))
        .to_owned();
    assert!(
        !work.addr_file().exists(),
        "the command wrote the address file"
    );
    let shown = cli_with(&work, &["task", "show", &id, "--json"], &clustered);
    shown.expect_code(0);
    assert_eq!(
        shown.json()["status"],
        "queued",
        "the command process ran the Task: {shown}"
    );

    let service = Service::start(&work, &[], &[]);
    service.wait_settled(1);
    service.stop();
}
