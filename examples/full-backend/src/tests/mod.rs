mod frame;
mod local_keys;
mod openapi;
mod token;

use super::{access, build_app, resources};
use frame::{read_frame, write_frame};
use kxed::prelude::*;
use kxed::testing::reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use kxed::testing::TestApp;
use std::future::Future;
use std::time::Duration;

fn run<F: Future<Output = ()>>(scenario: impl FnOnce(TestApp) -> F) {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async move {
            let running = TestApp::start(build_app(runtime_config()).unwrap())
                .await
                .unwrap();
            scenario(running).await;
        });
}

struct Response {
    status: u16,
    body: String,
}

async fn post_json(app: &TestApp, path: &str, body: &str, token: Option<&str>) -> Response {
    let request = app
        .post(path)
        .header(CONTENT_TYPE, "application/json")
        .body(body.to_owned());
    send(authorized(request, token)).await
}

async fn get(app: &TestApp, path: &str, token: Option<&str>) -> Response {
    send(authorized(app.get(path), token)).await
}

fn authorized(
    request: kxed::testing::reqwest::RequestBuilder,
    token: Option<&str>,
) -> kxed::testing::reqwest::RequestBuilder {
    match token {
        Some(token) => request.bearer_auth(token),
        None => request,
    }
}

async fn send(request: kxed::testing::reqwest::RequestBuilder) -> Response {
    let response = request.send().await.unwrap();
    Response {
        status: response.status().as_u16(),
        body: response.text().await.unwrap(),
    }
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

fn runtime_config() -> RuntimeConfig {
    access::runtime(|| {
        let mut loader = resources::config_loader()
            .environment("local")?
            .read_dotenv(false)
            .read_process_environment(false);
        for (key, value) in [
            ("tasks.storage.url", "sqlite::memory:"),
            ("server.http.bind", "127.0.0.1:0"),
            ("server.tcp.listeners.main.bind", "127.0.0.1:0"),
            ("server.udp.listeners.main.bind", "127.0.0.1:0"),
            ("fabric.cluster.bind", "127.0.0.1:0"),
            ("fabric.gossip.bind", "127.0.0.1:0"),
        ] {
            loader = loader.with_override(key, value)?;
        }
        Ok(loader)
    })
    .unwrap()
}

fn text_body(text: &str) -> String {
    kxed::serde_json::json!({ "text": text }).to_string()
}

fn assert_compute_serves(input: String, expected: String) {
    run(|running| async move {
        let operator = token::operator();
        let response = post_json(&running, "/compute", &text_body(&input), Some(&operator)).await;
        assert_eq!(response.status, 200, "{}", response.body);
        assert_eq!(response.body, format!("{expected}\n"));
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
fn compute_serves_the_documented_budget_of_1024_emoji() {
    assert_compute_serves("😀".repeat(1024), "😀".repeat(1024));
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
        let address = &running;
        let operator = token::operator();
        for input in ["a".repeat(1025), "汉".repeat(3000), "a".repeat(5000)] {
            let response =
                post_json(address, "/compute", &text_body(&input), Some(&operator)).await;
            assert_eq!(response.status, 413, "{}", response.body);
        }
        running.shutdown().await.unwrap();
    });
}

#[test]
fn jobs_map_permanent_client_errors_to_4xx() {
    run(|running| async move {
        let address = &running;
        let operator = token::operator();
        let report = text_body("report");
        let queued = post_json(address, "/jobs/alice?delay_ms=1", &report, Some(&operator)).await;
        assert_eq!(queued.status, 200, "{}", queued.body);
        for path in ["/jobs/alice?delay_ms=0", "/jobs/alice?delay_ms=60001"] {
            let response = post_json(address, path, &report, Some(&operator)).await;
            assert_eq!(response.status, 400, "{path}: {}", response.body);
        }
        let oversized = post_json(
            address,
            "/jobs/alice",
            &text_body(&"r".repeat(5000)),
            Some(&operator),
        )
        .await;
        assert_eq!(oversized.status, 413, "{}", oversized.body);
        running.shutdown().await.unwrap();
    });
}

#[test]
fn room_scores_settle_through_the_keyed_retrying_task() {
    run(|running| async move {
        let address = &running;
        let operator = token::operator();
        for (points, sealed) in [(7, "round=1 "), (5, "round=2 pending=0 settled=12 fence=")] {
            let body = format!(r#"{{"points":{points}}}"#);
            let accepted = post_json(address, "/rooms/alpha/score", &body, Some(&operator)).await;
            assert_eq!(accepted.status, 200, "{}", accepted.body);
            let deadline = kxed::tokio::time::Instant::now() + kxed::testing::EVENT_LIMIT;
            loop {
                let snapshot = get(address, "/rooms/alpha", Some(&operator)).await;
                if snapshot.body.starts_with(sealed) {
                    break;
                }
                assert!(
                    kxed::tokio::time::Instant::now() < deadline,
                    "{}",
                    snapshot.body
                );
                kxed::tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        running.shutdown().await.unwrap();
    });
}

const PROTECTED_POSTS: [&str; 8] = [
    "/push/1001",
    "/broadcast/lobby",
    "/compute",
    "/jobs/1001",
    "/audit",
    "/tasks/sleep?ms=0",
    "/cron/tick",
    "/rooms/alpha/score",
];

#[test]
fn side_effect_routes_and_uid_binding_reject_anonymous_callers() {
    run(|running| async move {
        let address = &running;
        let body = text_body("anonymous");
        for path in PROTECTED_POSTS {
            let response = post_json(address, path, &body, None).await;
            assert_eq!(response.status, 401, "{path}: {}", response.body);
        }
        for path in ["/rooms/alpha", "/tasks/00000000000000000000000000"] {
            assert_eq!(get(address, path, None).await.status, 401, "{path}");
        }
        assert_eq!(upgrade(address, "/ws", None).await.0, 401);
        running.shutdown().await.unwrap();
    });
}

#[test]
fn user_tokens_bind_only_their_subject_and_cannot_operate() {
    run(|running| async move {
        let address = &running;
        let user = token::user("1001");
        let body = text_body("not an operator");
        for path in PROTECTED_POSTS {
            let response = post_json(address, path, &body, Some(&user)).await;
            assert_eq!(response.status, 403, "{path}: {}", response.body);
        }
        let (status, _socket) = upgrade(address, "/ws", Some(&user)).await;
        assert_eq!(status, 101);
        let operator = token::operator();
        let deadline = kxed::tokio::time::Instant::now() + kxed::testing::EVENT_LIMIT;
        loop {
            let pushed =
                post_json(address, "/push/1001", &text_body("hello"), Some(&operator)).await;
            if pushed.status == 200 {
                break;
            }
            assert!(
                kxed::tokio::time::Instant::now() < deadline,
                "{}: {}",
                pushed.status,
                pushed.body
            );
            kxed::tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let unbound = post_json(address, "/push/1002", &text_body("hello"), Some(&operator)).await;
        assert_eq!(unbound.status, 404, "{}", unbound.body);
        running.shutdown().await.unwrap();
    });
}

#[test]
fn anonymous_tcp_clients_do_not_receive_lobby_broadcasts() {
    run(|running| async move {
        let mut tcp = running.tcp("main").await.unwrap().into_stream();
        write_frame(&mut tcp, b"mallory").await;
        write_frame(&mut tcp, b"ready").await;
        assert_eq!(read_frame(&mut tcp).await, b"ready");
        let operator = token::operator();
        let broadcast = post_json(
            &running,
            "/broadcast/lobby",
            &text_body("operator only"),
            Some(&operator),
        )
        .await;
        assert_eq!(broadcast.status, 200, "{}", broadcast.body);
        write_frame(&mut tcp, b"after").await;
        assert_eq!(read_frame(&mut tcp).await, b"after");
        running.shutdown().await.unwrap();
    });
}

#[test]
fn startup_fails_closed_without_the_signing_key() {
    let missing = access::runtime(|| {
        Ok(resources::config_loader()
            .environment("production")?
            .read_dotenv(false)
            .read_process_environment(false))
    });
    assert!(missing.is_err());
    let empty = access::runtime(|| {
        resources::config_loader()
            .environment("production")?
            .read_dotenv(false)
            .read_process_environment(false)
            .with_override("access.jwt_key_base64", "")
    });
    let message = empty.err().unwrap().to_string();
    assert!(
        message.contains("jwt_key_base64 must not be empty"),
        "{message}"
    );
}

#[test]
fn concurrent_plugin_probes_all_succeed() {
    run(|running| async move {
        let probes = (0..64).map(|_| {
            let request = running.get("/plugins");
            kxed::tokio::spawn(async move { send(request).await })
        });
        for probe in probes.collect::<Vec<_>>() {
            let response = probe.await.unwrap();
            assert_eq!(response.status, 200, "{}", response.body);
            let status: kxed::serde_json::Value =
                kxed::serde_json::from_str(&response.body).unwrap();
            assert_eq!(status["backend"], "process_local", "{}", response.body);
            assert_eq!(status["redis"], "not_configured", "{}", response.body);
        }
        running.shutdown().await.unwrap();
    });
}
