//! 出站 HTTP 走真实路由：`App::provide(HttpFake)` 替换上游，handler 里 `ctx.http()` 的期限取准入时刻加 `server.http.handler_timeout`。

use crate::transport_limits::{http_get, split_response, transport_config};
use kxed::plugins::http_client::{FakeResponse, HttpClientPlugin, HttpFake, Method};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use std::time::Duration;

const RATE: &str = "https://api.example.com/rate";
/// 比 handler 期限长：第一次失败之后的退避等不完，重试必须停下，而不是等到 handler 超时被丢弃。
const BACKOFF: Duration = Duration::from_secs(3);

async fn start(fake: HttpFake, handler_timeout: &str) -> kxed::app::Running {
    App::new()
        .config(transport_config(&[(
            "server.http.handler_timeout",
            json!(handler_timeout),
        )]))
        .provide(fake)
        .plugin(HttpClientPlugin::new())
        .routes(|router| {
            router.get("/rate", |ctx: AppCtx| async move {
                let rate: Value = ctx
                    .http()?
                    .get(RATE)
                    .retry(5, BACKOFF)
                    .receive_json()
                    .await?;
                Ok::<_, AppErr>(Json(rate))
            });
        })
        .start()
        .await
        .expect("start")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handler_calls_the_provided_fake_with_the_request_id() {
    let fake = HttpFake::new().route(Method::GET, RATE, |_| {
        FakeResponse::json(&json!({ "usd": 7.1 }))
    });
    let running = start(fake.clone(), "30s").await;
    let response = http_get(running.http, "/rate", "x-request-id: req-77\r\n").await;
    running.shutdown().await.expect("shutdown");
    let (status, body) = split_response(&response);
    assert_eq!((status, body), (200, r#"{"usd":7.1}"#), "{response}");
    fake.assert_sent(|sent| {
        sent.is(Method::GET, RATE) && sent.header("x-request-id") == Some("req-77")
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_handler_timeout_stops_outbound_retries_before_the_handler_is_dropped() {
    let fake = HttpFake::new().route(Method::GET, RATE, |_| FakeResponse::connect_failure());
    let running = start(fake.clone(), "1s").await;
    let response = http_get(running.http, "/rate", "").await;
    running.shutdown().await.expect("shutdown");
    let (status, body) = split_response(&response);
    assert_eq!(status, 503, "{response}");
    let body: Value = kxed::serde_json::from_str(body).expect("json body");
    assert_eq!(body["error"], "http_client_unavailable", "{body}");
    fake.assert_sent_count(1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unrouted_call_never_reaches_the_network() {
    let running = start(HttpFake::new(), "30s").await;
    let response = http_get(running.http, "/rate", "").await;
    running.shutdown().await.expect("shutdown");
    let (status, body) = split_response(&response);
    assert_eq!(status, 500, "{response}");
    assert!(body.contains("http_client_fake_route_not_found"), "{body}");
}
