mod frame;
mod ledger;
mod local_keys;
mod notice;
mod openapi;
mod rates;
mod reports;
mod token;
mod transport;

use super::{build_app, resources};
use kxed::prelude::*;
use kxed::serde_json::{Value, json};
use kxed::testing::reqwest::Method;
use kxed::testing::reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use kxed::testing::{EVENT_LIMIT, TestApp, TestResponse};
use kxed::tokio::time::{Instant, sleep};
use std::future::Future;
use std::time::Duration;

fn run<F: Future<Output = ()>>(scenario: impl FnOnce(TestApp) -> F) {
    run_app(|| build_app(local_loader()).unwrap(), scenario);
}

/// `app` 在测试 runtime 里构造，测试据此在 `build_app` 的结果上追加 `provide(..)` 这类替身。
fn run_app<F: Future<Output = ()>>(app: impl FnOnce() -> App, scenario: impl FnOnce(TestApp) -> F) {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async move {
            let running = TestApp::start(app()).await.unwrap();
            scenario(running).await;
        });
}

/// 握手成功返回 101 并交回连接：升级后的连接要保持打开，推送才有接收方。
async fn upgrade(
    app: &TestApp,
    path: &str,
    token: Option<&str>,
) -> (u16, Option<kxed::testing::TestWs>) {
    let mut headers = HeaderMap::new();
    if let Some(token) = token {
        let value = HeaderValue::from_str(&format!("Bearer {token}")).unwrap();
        headers.insert(AUTHORIZATION, value);
    }
    match app.ws_with(path, headers).await {
        Ok(socket) => (101, Some(socket)),
        Err(error) => (error.status().expect("handshake response").as_u16(), None),
    }
}

fn temp_sqlite_url() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "kxed-example-full-backend-{}-{}.sqlite",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    format!("sqlite://{}?mode=rwc", path.display())
}

fn local_loader() -> ConfigLoader {
    let sqlite = temp_sqlite_url();
    kxed::testing::ephemeral(loader("local"))
        .with_override("database.url", sqlite.as_str())
        .unwrap()
        .with_override("tasks.storage.url", sqlite)
        .unwrap()
        .with_override("server.tcp.listeners.main.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.udp.listeners.main.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.handler_timeout", "120s")
        .unwrap()
}

fn loader(environment: &str) -> ConfigLoader {
    resources::config_loader()
        .environment(environment)
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false)
}

fn message(text: &str) -> Value {
    json!({ "text": text })
}

fn assert_compute_serves(input: String, expected: String) {
    run(|running| async move {
        let operator = running.client().with_token(token::operator());
        let response = operator.post_json("/compute", &message(&input)).await;
        response.assert_status(200);
        assert_eq!(response.text(), format!("{expected}\n"));
        running.shutdown().await.unwrap();
    });
}

#[test]
fn compute_serves_the_documented_budget_of_1024_ascii_characters() {
    assert_compute_serves("a".repeat(1024), "A".repeat(1024));
}

#[test]
fn compute_serves_the_documented_budget_of_1024_cjk_characters() {
    assert_compute_serves("汉".repeat(1024), "汉".repeat(1024));
}

#[test]
fn compute_serves_the_documented_budget_of_1024_four_byte_characters() {
    assert_compute_serves("𠀀".repeat(1024), "𠀀".repeat(1024));
}

#[test]
fn compute_trims_padding_before_uppercasing_eszett() {
    assert_compute_serves(
        format!("{}ß{}", " ".repeat(10_000), " ".repeat(10_000)),
        "SS".to_owned(),
    );
}

#[test]
fn compute_rejects_input_over_the_documented_budget_with_413() {
    run(|running| async move {
        let operator = running.client().with_token(token::operator());
        for input in ["a".repeat(1025), "汉".repeat(3000), "a".repeat(5000)] {
            operator
                .post_json("/compute", &message(&input))
                .await
                .assert_status(413);
        }
        running.shutdown().await.unwrap();
    });
}

#[test]
fn jobs_map_permanent_client_errors_to_4xx() {
    run(|running| async move {
        let operator = running.client().with_token(token::operator());
        let report = message("report");
        operator
            .post_json("/jobs/alice?delay_ms=1", &report)
            .await
            .assert_status(200);
        for path in ["/jobs/alice?delay_ms=0", "/jobs/alice?delay_ms=60001"] {
            operator.post_json(path, &report).await.assert_status(400);
        }
        operator
            .post_json("/jobs/alice", &message(&"r".repeat(5000)))
            .await
            .assert_status(413);
        running.shutdown().await.unwrap();
    });
}

#[test]
fn room_scores_settle_through_the_keyed_retrying_task() {
    run(|running| async move {
        let operator = running.client().with_token(token::operator());
        for (points, sealed) in [(7, "round=1 "), (5, "round=2 pending=0 settled=12 fence=")] {
            operator
                .post_json("/rooms/alpha/score", &json!({ "points": points }))
                .await
                .assert_status(200);
            let deadline = Instant::now() + EVENT_LIMIT;
            loop {
                let snapshot = operator.get("/rooms/alpha").await.text();
                if snapshot.starts_with(sealed) {
                    break;
                }
                assert!(Instant::now() < deadline, "{snapshot}");
                sleep(Duration::from_millis(100)).await;
            }
        }
        running.shutdown().await.unwrap();
    });
}

const ID: &str = "00000000000000000000000000";

/// operator 组的全部路由：组上的 `require_role` layer 先于 handler 拒绝每个方法与路径。
fn operator_routes() -> Vec<(Method, String)> {
    vec![
        (Method::POST, "/audit".to_owned()),
        (Method::GET, "/audit/probe".to_owned()),
        (Method::POST, "/compute".to_owned()),
        (Method::POST, "/jobs/user%3A1001".to_owned()),
        (Method::POST, "/tasks/sleep?ms=0".to_owned()),
        (Method::GET, format!("/tasks/{ID}")),
        (Method::DELETE, format!("/tasks/{ID}")),
        (Method::GET, format!("/tasks/{ID}/result")),
        (Method::POST, "/cron/tick".to_owned()),
        (Method::DELETE, format!("/cron/{ID}")),
        (Method::GET, format!("/cron/{ID}/runs")),
        (Method::GET, "/rooms/alpha".to_owned()),
        (Method::POST, "/rooms/alpha/score".to_owned()),
        (Method::POST, "/notify/1001".to_owned()),
        (Method::GET, "/notify/1001".to_owned()),
        (Method::POST, "/push/user%3A1001".to_owned()),
        (Method::POST, "/broadcast/lobby".to_owned()),
    ]
}

async fn anonymous(app: &TestApp, method: Method, path: &str) -> TestResponse {
    app.request(method, path).json(&message("x")).await
}

#[test]
fn side_effect_routes_and_uid_binding_reject_anonymous_callers() {
    run(|running| async move {
        for (method, path) in operator_routes() {
            anonymous(&running, method, &path).await.assert_status(401);
        }
        assert_eq!(upgrade(&running, "/ws", None).await.0, 401);
        running.shutdown().await.unwrap();
    });
}

#[test]
fn user_tokens_bind_only_their_subject_and_cannot_operate() {
    run(|running| async move {
        let user_token = token::user("1001");
        let user = running.client().with_token(user_token.as_str());
        for (method, path) in operator_routes() {
            user.request(method, &path)
                .json(&message("x"))
                .await
                .assert_status(403)
                .assert_error_code("forbidden");
        }
        let (status, _socket) = upgrade(&running, "/ws", Some(&user_token)).await;
        assert_eq!(status, 101);
        let operator = running.client().with_token(token::operator());
        let deadline = Instant::now() + EVENT_LIMIT;
        loop {
            let pushed = operator
                .post_json("/push/user%3A1001", &message("hello"))
                .await;
            if pushed.status() == 200 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{}: {}",
                pushed.status(),
                pushed.text()
            );
            sleep(Duration::from_millis(50)).await;
        }
        for other in ["/push/user%3A1002", "/push/1001"] {
            operator
                .post_json(other, &message("hello"))
                .await
                .assert_status(404);
        }
        running.shutdown().await.unwrap();
    });
}

#[test]
fn startup_fails_closed_without_the_signing_key() {
    let missing = build_app(loader("production")).unwrap().check_config();
    assert!(
        missing
            .errors
            .iter()
            .any(|error| error.contains("requires jwt.secret")),
        "{missing}"
    );
    let empty = loader("production")
        .with_override("auth.jwt.secret", "")
        .unwrap();
    let empty = build_app(empty).unwrap().check_config();
    assert!(
        empty
            .errors
            .iter()
            .any(|error| error.contains("JWT key material is empty")),
        "{empty}"
    );
}

#[test]
fn concurrent_plugin_probes_all_succeed() {
    run(|running| async move {
        let probes = (0..64).map(|_| {
            let request = running.get_json("/plugins");
            kxed::tokio::spawn(async move { request.await })
        });
        for probe in probes.collect::<Vec<_>>() {
            probe
                .await
                .unwrap()
                .assert_status(200)
                .assert_json(json!({ "backend": "process_local", "redis": "not_configured" }));
        }
        running.shutdown().await.unwrap();
    });
}
