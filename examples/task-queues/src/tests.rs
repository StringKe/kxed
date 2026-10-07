use super::jobs::{ChargeCard, ExportReport};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::testing::TestApp;
use kxed::{TaskId, TaskService, TaskSpec, TaskStatus};
use std::time::Duration;

const TOKEN: &str = "operator-secret-token";
/// 等待事件的统一守护上限，低于 nextest 的 60s。
const EVENT_LIMIT: Duration = Duration::from_secs(55);

async fn start() -> TestApp {
    let mut loader = ConfigLoader::testing();
    for path in [
        "server.http.bind",
        "server.tcp.bind",
        "server.udp.bind",
        "fabric.cluster.bind",
        "fabric.gossip.bind",
    ] {
        loader = loader.with_override(path, "127.0.0.1:0").unwrap();
    }
    let loader = loader
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap();
    TestApp::start(super::app(loader, TOKEN.to_owned()).unwrap())
        .await
        .unwrap()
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
    body["task_id"].as_str().unwrap().parse().unwrap()
}

async fn settle<T: TaskSpec>(app: &TestApp, id: TaskId) -> TaskStatus {
    let handle = app
        .app()
        .require_state::<TaskService>()
        .unwrap()
        .lookup::<T>(id)
        .await
        .unwrap();
    kxed::tokio::time::timeout(EVENT_LIMIT, handle.result())
        .await
        .expect("the task reaches a terminal state")
        .unwrap();
    handle.status().await.unwrap()
}

async fn gateway(app: &TestApp, state: &str) {
    let (status, _) = call(app.post(&format!("/gateway/{state}"))).await;
    assert_eq!(status, 204);
}

/// 空 token 会让不带 `Authorization` 的请求通过比较，空串与过短的 token 都拒绝构造应用。
#[test]
fn empty_or_short_admin_tokens_refuse_to_build_the_app() {
    for token in ["", "short-token"] {
        let error = super::app(ConfigLoader::testing(), token.to_owned())
            .err()
            .expect("the app refuses the token");
        assert!(error.to_string().contains("at least 16 bytes"), "{error}");
    }
}

/// 网关下线时扣款进入死信；运维路由要求 token，列出死信后重放成新 Task，旧 id 查不到。
#[tokio::test(flavor = "multi_thread")]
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
    assert_eq!(page["letters"][0]["identity"], ChargeCard::IDENTITY);
    assert_eq!(page["next"], Value::Null);
    let filtered = format!("/admin/tasks/dead?identity={}", ExportReport::IDENTITY);
    let (_, other) = call(app.get(&filtered).bearer_auth(TOKEN)).await;
    assert_eq!(other["letters"], json!([]));
    let (status, _) = call(app.get("/admin/tasks/dead?limit=0").bearer_auth(TOKEN)).await;
    assert_eq!(status, 400);

    gateway(&app, "up").await;
    let requeue = format!("/admin/tasks/dead/{dead}/requeue");
    let (status, body) = call(app.post(&requeue).bearer_auth(TOKEN)).await;
    assert_eq!(status, 200, "{body}");
    let replacement: TaskId = body["task_id"].as_str().unwrap().parse().unwrap();
    assert_ne!(replacement, dead);
    let (status, _) = call(app.get(&format!("/charges/{dead}/status"))).await;
    assert_eq!(status, 404);
    assert_eq!(
        settle::<ChargeCard>(&app, replacement).await,
        TaskStatus::Succeeded
    );
    let (status, _) = call(app.post(&requeue).bearer_auth(TOKEN)).await;
    assert_eq!(status, 404);
    app.shutdown().await.unwrap();
}

/// 清理让死信立即离开列表；报表走 `reports` 队列，单次提交可以抬升优先级。
#[tokio::test(flavor = "multi_thread")]
async fn purged_dead_letters_leave_the_list_and_reports_run_in_their_queue() {
    let app = start().await;
    gateway(&app, "down").await;
    let dead = submitted(&app, "/charges/8").await;
    assert_eq!(settle::<ChargeCard>(&app, dead).await, TaskStatus::Dead);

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
