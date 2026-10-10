use super::jobs::{ChargeCard, ExportReport, DAILY_SALES, MONTHLY_LEDGER};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::task::{TaskId, TaskSpec, TaskStatus};
use kxed::testing::{TestApp, EVENT_LIMIT};

const TOKEN: &str = "operator-secret-token";

fn loader(storage_url: &str) -> ConfigLoader {
    kxed::testing::config()
        .with_override("tasks.storage.url", storage_url)
        .unwrap()
        .with_override("task_queues.admin_token", TOKEN)
        .unwrap()
}

async fn start_on(storage_url: &str) -> TestApp {
    TestApp::start(super::app().config(loader(storage_url)))
        .await
        .unwrap()
}

async fn start() -> TestApp {
    start_on("sqlite::memory:").await
}

async fn call(request: kxed::testing::reqwest::RequestBuilder) -> (u16, Value) {
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let body = response.text().await.unwrap();
    (
        status,
        kxed::serde_json::from_str(&body).unwrap_or(Value::Null),
    )
}

async fn submitted(app: &TestApp, path: &str) -> TaskId {
    let (status, body) = call(app.post(path)).await;
    assert_eq!(status, 202, "{body}");
    kxed::serde_json::from_value(body["task_id"].clone()).unwrap()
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
    let (status, _) = call(app.post(&format!("/gateway/{state}"))).await;
    assert_eq!(status, 204);
}

/// 空 token 会让不带 `Authorization` 的请求通过比较，未设置、空串与过短的 token 都在预检与启动前被拒，报错不回显 token。
#[test]
fn missing_empty_or_short_admin_tokens_fail_the_config_check() {
    let configured = |token: &str| {
        ConfigLoader::testing()
            .with_override("task_queues.admin_token", token)
            .unwrap()
    };
    for loader in [
        ConfigLoader::testing(),
        configured(""),
        configured("short-token"),
    ] {
        let report = super::app().config(loader).check_config();
        assert!(!report.is_ok(), "{report}");
        let error = report.errors.join("\n");
        assert!(
            error.contains("task_queues") && error.contains("at least 16 bytes"),
            "{error}"
        );
        assert!(!error.contains("short-token"), "{error}");
    }
}

/// 运维 token 与其他配置一样经 `.env` 与 `KXED__TASK_QUEUES__ADMIN_TOKEN` 读取。
#[test]
fn the_admin_token_is_read_from_kxed_variables() {
    let root = std::env::temp_dir().join(format!("task-queues-dotenv-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join(".env"),
        format!("KXED__TASK_QUEUES__ADMIN_TOKEN={TOKEN}\n"),
    )
    .unwrap();
    let repository = ConfigLoader::testing()
        .root(root.clone())
        .read_dotenv(true)
        .load();
    let _ = std::fs::remove_dir_all(&root);
    let config = repository
        .unwrap()
        .config::<super::config::TaskQueuesConfig>()
        .unwrap();
    assert_eq!(config.admin_token.expose_secret(), TOKEN);
}

/// 网关下线时扣款进入死信；运维路由要求 token，列出死信后重放成新 Task，旧 id 查不到。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn dead_charges_are_listed_and_requeued_through_the_admin_routes() {
    let app = start().await;
    gateway(&app, "down").await;
    let dead = submitted(&app, "/charges/7").await;
    assert_eq!(settle::<ChargeCard>(&app, dead).await, TaskStatus::Dead);

    let (status, _) = call(app.get("/admin/tasks/dead")).await;
    assert_eq!(status, 401);
    let (status, _) = call(app.get("/admin/tasks/dead").bearer_auth("wrong")).await;
    assert_eq!(status, 401);

    let (status, page) = call(app.get("/admin/tasks/dead").bearer_auth(TOKEN)).await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["letters"].as_array().unwrap().len(), 1, "{page}");
    assert_eq!(page["letters"][0]["id"], dead.to_string());
    assert_eq!(page["letters"][0]["name"], ChargeCard::IDENTITY);
    assert_eq!(page["next"], Value::Null);
    let filtered = format!("/admin/tasks/dead?name={}", ExportReport::IDENTITY);
    let (_, other) = call(app.get(&filtered).bearer_auth(TOKEN)).await;
    assert_eq!(other["letters"], json!([]));
    for limit in [0, 257] {
        let page = format!("/admin/tasks/dead?limit={limit}");
        let (status, body) = call(app.get(&page).bearer_auth(TOKEN)).await;
        assert_eq!((status, &body["error"]), (400, &json!("task_invalid_page")));
    }
    let (status, _) = call(app.get("/admin/tasks/backlog")).await;
    assert_eq!(status, 401);
    let (status, backlog) = call(app.get("/admin/tasks/backlog").bearer_auth(TOKEN)).await;
    assert_eq!(status, 200, "{backlog}");
    let charges = backlog["backlog"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["name"] == ChargeCard::IDENTITY)
        .count();
    assert_eq!(charges, 0, "a dead letter is not backlog: {backlog}");

    gateway(&app, "up").await;
    let requeue = format!("/admin/tasks/dead/{dead}/requeue");
    let (status, body) = call(app.post(&requeue).bearer_auth(TOKEN)).await;
    assert_eq!(status, 200, "{body}");
    let replacement: TaskId = kxed::serde_json::from_value(body["task_id"].clone()).unwrap();
    assert_ne!(replacement, dead);
    let (status, _) = call(app.get(&format!("/charges/{dead}/status"))).await;
    assert_eq!(status, 404);
    assert_eq!(
        settle::<ChargeCard>(&app, replacement).await,
        TaskStatus::Succeeded
    );
    let (status, _) = call(app.post(&requeue).bearer_auth(TOKEN)).await;
    assert_eq!(status, 404);
    let (status, body) = call(
        app.post("/admin/tasks/dead/not-an-id/requeue")
            .bearer_auth(TOKEN),
    )
    .await;
    assert_eq!((status, &body["error"]), (400, &json!("invalid_path")));
    app.shutdown().await.unwrap();
}

/// 按页重放：每次请求处理一页，客户端把响应里的 `next` 作为下一次的 `after`，直到 `next` 为 `null`。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn dead_charges_are_replayed_page_by_page() {
    let app = start().await;
    gateway(&app, "down").await;
    let mut dead = Vec::new();
    for order in [21, 22] {
        let id = submitted(&app, &format!("/charges/{order}")).await;
        assert_eq!(settle::<ChargeCard>(&app, id).await, TaskStatus::Dead);
        dead.push(id);
    }
    gateway(&app, "up").await;

    let (status, body) = call(
        app.post("/admin/tasks/dead/requeue?after=broken")
            .bearer_auth(TOKEN),
    )
    .await;
    assert_eq!((status, &body["error"]), (400, &json!("invalid_query")));
    let mut replayed = Vec::new();
    let mut path = "/admin/tasks/dead/requeue?limit=1".to_owned();
    loop {
        let (status, page) = call(app.post(&path).bearer_auth(TOKEN)).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["failed"], json!([]));
        for entry in page["requeued"].as_array().unwrap() {
            let old: TaskId = kxed::serde_json::from_value(entry["id"].clone()).unwrap();
            let new: TaskId = kxed::serde_json::from_value(entry["task_id"].clone()).unwrap();
            replayed.push(old);
            assert_eq!(settle::<ChargeCard>(&app, new).await, TaskStatus::Succeeded);
        }
        match page["next"].as_str() {
            Some(next) => path = format!("/admin/tasks/dead/requeue?limit=1&after={next}"),
            None => break,
        }
    }
    replayed.sort();
    dead.sort();
    assert_eq!(replayed, dead);
    app.shutdown().await.unwrap();
}

/// 清理让死信立即离开列表；报表走 `reports` 队列，单次提交可以抬升优先级。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn purged_dead_letters_leave_the_list_and_reports_run_in_their_queue() {
    let app = start().await;
    gateway(&app, "down").await;
    let dead = submitted(&app, "/charges/8").await;
    assert_eq!(settle::<ChargeCard>(&app, dead).await, TaskStatus::Dead);

    let too_many = json!({ "ids": vec![dead.to_string(); 257] });
    let (status, body) = call(
        app.post("/admin/tasks/dead/purge")
            .bearer_auth(TOKEN)
            .header("content-type", "application/json")
            .body(too_many.to_string()),
    )
    .await;
    assert_eq!((status, &body["error"]), (400, &json!("task_invalid_page")));

    let purge = json!({ "ids": [dead.to_string()] });
    let (status, body) = call(
        app.post("/admin/tasks/dead/purge")
            .bearer_auth(TOKEN)
            .header("content-type", "application/json")
            .body(purge.to_string()),
    )
    .await;
    assert_eq!((status, &body["purged"]), (200, &json!(1)), "{body}");
    let (_, page) = call(app.get("/admin/tasks/dead").bearer_auth(TOKEN)).await;
    assert_eq!(page["letters"], json!([]));

    let report = submitted(&app, "/reports/monthly?urgent=true").await;
    assert_eq!(
        settle::<ExportReport>(&app, report).await,
        TaskStatus::Succeeded
    );
    app.shutdown().await.unwrap();
}

/// 同一个 Task 类型的两份报表计划按名字各占一条。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn both_report_schedules_are_declared_by_name() {
    let app = start().await;
    let mut names: Vec<String> = app
        .cron_schedules::<ExportReport>(None, 16)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|schedule| schedule.name)
        .collect();
    names.sort();
    assert_eq!(names, [DAILY_SALES, MONTHLY_LEDGER]);
    app.shutdown().await.unwrap();
}

fn remove_sqlite(file: &std::path::Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", file.display()));
    }
}

/// 服务进程停机期间，管理命令把扣款死信重放进共享存储；服务进程重启后执行新 Task。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_replay_command_requeues_dead_charges_for_the_service() {
    let file =
        std::env::temp_dir().join(format!("task-queues-replay-{}.sqlite", std::process::id()));
    remove_sqlite(&file);
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let app = start_on(&url).await;
    gateway(&app, "down").await;
    let dead = submitted(&app, "/charges/9").await;
    assert_eq!(settle::<ChargeCard>(&app, dead).await, TaskStatus::Dead);
    app.shutdown().await.unwrap();

    let replayed = super::command::run(loader(&url)).await.unwrap();
    assert_eq!(replayed.len(), 1);
    assert_ne!(replayed[0], dead);

    let app = start_on(&url).await;
    assert_eq!(
        settle::<ChargeCard>(&app, replayed[0]).await,
        TaskStatus::Succeeded
    );
    let (_, page) = call(app.get("/admin/tasks/dead").bearer_auth(TOKEN)).await;
    assert_eq!(page["letters"], json!([]));
    app.shutdown().await.unwrap();
    remove_sqlite(&file);
}
