use super::backlog::{ReportBacklogHigh, WatchReportBacklog};
use super::jobs::{ChargeCard, ExportReport, DAILY_SALES, MONTHLY_LEDGER};
use super::orders::OrderPlaced;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::task::{TaskId, TaskService, TaskSpec, TaskStatus};
use kxed::testing::{CommandOutcome, TestApp, EVENT_LIMIT};
use std::path::PathBuf;

/// 命令进程与服务进程经同一个 SQLite 文件共享 Task 存储；内存库只在各自的 App 里可见。
struct Storage {
    file: PathBuf,
}

impl Storage {
    fn new(name: &str) -> Self {
        let file =
            std::env::temp_dir().join(format!("task-queues-{name}-{}.sqlite", std::process::id()));
        let storage = Self { file };
        storage.remove();
        storage
    }

    fn url(&self) -> String {
        format!("sqlite://{}?mode=rwc", self.file.display())
    }

    fn remove(&self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.file.display()));
        }
    }
}

impl Drop for Storage {
    fn drop(&mut self) {
        self.remove();
    }
}

/// 与部署一样只写 `database.url`，Task 存储沿用这个业务库文件。
fn loader(storage_url: &str) -> ConfigLoader {
    kxed::testing::config()
        .with_override("database.url", storage_url)
        .unwrap()
}

async fn start_on(storage_url: &str) -> TestApp {
    TestApp::start(super::app().config(loader(storage_url)))
        .await
        .unwrap()
}

/// 与 `./kxed-task-queues <args>` 相同的分发，stdout 与 stderr 收进内存。
async fn command(storage_url: &str, args: &[&str]) -> CommandOutcome {
    super::app()
        .config(loader(storage_url))
        .call(args.iter().copied())
        .await
}

fn json_output(outcome: &CommandOutcome) -> Value {
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    kxed::serde_json::from_str(&outcome.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", outcome.stdout))
}

fn task_id(value: &Value) -> TaskId {
    value.as_str().unwrap().parse().unwrap()
}

async fn submitted(app: &TestApp, path: &str) -> TaskId {
    let response = app.post(path).send().await.unwrap();
    assert_eq!(response.status().as_u16(), 202);
    let body: Value = kxed::serde_json::from_str(&response.text().await.unwrap()).unwrap();
    task_id(&body["task_id"])
}

async fn settle<T: TaskSpec>(app: &TestApp, id: TaskId) -> TaskStatus {
    let handle = app.lookup_task::<T>(id).await.unwrap();
    kxed::tokio::time::timeout(EVENT_LIMIT, handle.outcome())
        .await
        .expect("the task reaches a terminal state")
        .unwrap();
    handle.status().await.unwrap()
}

async fn gateway(app: &TestApp, state: &str) {
    let response = app.post(&format!("/gateway/{state}")).send().await.unwrap();
    assert_eq!(response.status().as_u16(), 204);
}

/// 服务进程停机期间，内建命令在共享存储上列出、重放与清理扣款死信；服务进程重启后执行重放出的新 Task。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn dead_charges_are_listed_retried_and_purged_with_the_builtin_commands() {
    let storage = Storage::new("dead");
    let url = storage.url();
    let app = start_on(&url).await;
    gateway(&app, "down").await;
    let mut dead = Vec::new();
    for order in [7, 8, 9] {
        let id = submitted(&app, &format!("/charges/{order}")).await;
        assert_eq!(settle::<ChargeCard>(&app, id).await, TaskStatus::Dead);
        dead.push(id);
    }
    app.shutdown().await.unwrap();

    let page = json_output(&command(&url, &["--json", "task", "dead", "list"]).await);
    let letters = page["items"].as_array().expect("a paged list");
    assert!(
        letters
            .iter()
            .all(|letter| letter["name"] == ChargeCard::NAME),
        "{page}"
    );
    let mut listed: Vec<TaskId> = letters
        .iter()
        .map(|letter| task_id(&letter["id"]))
        .collect();
    listed.sort();
    dead.sort();
    assert_eq!(listed, dead);
    assert_eq!(page["next"], Value::Null);
    let other = command(
        &url,
        &[
            "--json",
            "task",
            "dead",
            "list",
            "--name",
            ExportReport::NAME,
        ],
    )
    .await;
    assert_eq!(json_output(&other)["items"], json!([]));

    let malformed = command(&url, &["task", "dead", "retry", "not-an-id"]).await;
    assert_eq!(malformed.code, 64, "{}", malformed.stderr);
    let first = dead[0].to_string();
    let retried = json_output(&command(&url, &["--json", "task", "dead", "retry", &first]).await);
    assert_eq!(retried["items"][0]["old_id"], first.as_str(), "{retried}");
    let replacement = task_id(&retried["items"][0]["new_id"]);
    assert_ne!(replacement, dead[0]);

    let second = dead[1].to_string();
    let refused = command(&url, &["task", "dead", "purge", &second]).await;
    assert_eq!(refused.code, 64, "{}", refused.stderr);
    assert!(refused.stderr.contains("--force"), "{}", refused.stderr);
    let purge = ["--json", "task", "dead", "purge", "--force", &second];
    let purged = json_output(&command(&url, &purge).await);
    assert_eq!(purged["purged"], 1, "{purged}");

    let all = [
        "--json",
        "task",
        "dead",
        "retry",
        "--all",
        "--name",
        ChargeCard::NAME,
    ];
    let rest = json_output(&command(&url, &all).await);
    assert_eq!(rest["items"].as_array().map(Vec::len), Some(1), "{rest}");
    assert_eq!(rest["items"][0]["old_id"], dead[2].to_string().as_str());
    let last = task_id(&rest["items"][0]["new_id"]);
    let empty = json_output(&command(&url, &["--json", "task", "dead", "list"]).await);
    assert_eq!(empty["items"], json!([]));

    let app = start_on(&url).await;
    for id in [replacement, last] {
        assert_eq!(settle::<ChargeCard>(&app, id).await, TaskStatus::Succeeded);
    }
    let old = app
        .get(&format!("/charges/{}/status", dead[0]))
        .send()
        .await
        .unwrap();
    assert_eq!(
        old.status().as_u16(),
        404,
        "a retried dead letter is gone under its old id"
    );
    app.shutdown().await.unwrap();
}

/// 同一个 Task 类型的两份报表计划按名字各占一条，`cron list` 在共享存储上读到它们与下次触发时间。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn both_report_schedules_are_listed_by_name() {
    let storage = Storage::new("cron");
    let url = storage.url();
    start_on(&url).await.shutdown().await.unwrap();

    let listed = command(
        &url,
        &["--json", "cron", "list", "--task", ExportReport::NAME],
    )
    .await;
    let page = json_output(&listed);
    let schedules = page["items"].as_array().expect("one row per schedule");
    assert!(page["next"].is_null(), "{page}");
    let mut names: Vec<&str> = schedules
        .iter()
        .filter_map(|schedule| schedule["name"].as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, [DAILY_SALES, MONTHLY_LEDGER]);
    assert!(
        schedules
            .iter()
            .all(|schedule| schedule["next_due_ms"].is_u64()),
        "{schedules:?}"
    );
}

/// 报表走 `reports` 队列，单次提交可以抬升优先级，声明上的 `low` 不变。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_urgent_report_runs_in_its_queue() {
    let storage = Storage::new("report");
    let app = start_on(&storage.url()).await;
    let report = submitted(&app, "/reports/monthly?urgent=true").await;
    assert_eq!(
        settle::<ExportReport>(&app, report).await,
        TaskStatus::Succeeded
    );
    app.shutdown().await.unwrap();
}

/// `reports` 队列暂停时提交两份报表，它们留在共享存储里等待领取；阈值为 1 的积压检查读到 2 条，发布一条 `ReportBacklogHigh`。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_report_backlog_over_its_limit_publishes_an_event() {
    let storage = Storage::new("backlog");
    let app = start_on(&storage.url()).await;
    let tasks = app.require_state::<TaskService>().unwrap();
    tasks.pause_queue("reports").await.unwrap();
    for name in ["weekly", "quarterly"] {
        submitted(&app, &format!("/reports/{name}")).await;
    }
    let watch = tasks.submit(WatchReportBacklog { limit: 1 }).await.unwrap();
    assert_eq!(
        settle::<WatchReportBacklog>(&app, watch.id()).await,
        TaskStatus::Succeeded
    );
    app.wait_until("ReportBacklogHigh is published", |app| {
        !app.emitted::<ReportBacklogHigh>().is_empty()
    })
    .await;
    let alerts = app.emitted::<ReportBacklogHigh>();
    app.shutdown().await.unwrap();
    let alerts: Vec<(u64, u64)> = alerts
        .into_iter()
        .map(|alert| (alert.queued, alert.limit))
        .collect();
    assert_eq!(alerts, [(2, 1)]);
}

/// 扣款 handler 提交一条 `ChargeCard`，输入里是路径上的订单号；断言提交本身，不靠副作用。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_charge_request_submits_one_charge_card() {
    let storage = Storage::new("charge");
    let app = start_on(&storage.url()).await;
    submitted(&app, "/charges/42").await;
    let charges = app.submissions::<ChargeCard>();
    app.shutdown().await.unwrap();
    let orders: Vec<u64> = charges
        .into_iter()
        .map(|charge| charge.input.order)
        .collect();
    assert_eq!(orders, [42]);
}

/// 下单在一个事务里写订单行、`.within` 提交扣款并发布 `OrderPlaced`；提交后扣款执行，事件随后发布。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_order_commits_its_charge_and_event_together() {
    let storage = Storage::new("orders");
    let app = start_on(&storage.url()).await;
    let response = app.post("/orders/42").send().await.unwrap();
    assert_eq!(response.status().as_u16(), 201);
    let body: Value = kxed::serde_json::from_str(&response.text().await.unwrap()).unwrap();
    let charge = task_id(&body["task_id"]);
    assert_eq!(
        settle::<ChargeCard>(&app, charge).await,
        TaskStatus::Succeeded
    );
    app.wait_until("OrderPlaced is published after the commit", |app| {
        !app.emitted::<OrderPlaced>().is_empty()
    })
    .await;
    let placed = app.emitted::<OrderPlaced>();
    let charges = app.submissions::<ChargeCard>();
    app.shutdown().await.unwrap();
    let orders: Vec<u64> = charges
        .into_iter()
        .map(|charge| charge.input.order)
        .collect();
    assert_eq!(orders, [42]);
    let placed: Vec<u64> = placed.into_iter().map(|event| event.order).collect();
    assert_eq!(placed, [42]);
}
