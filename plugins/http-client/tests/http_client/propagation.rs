//! 出站请求带上当前请求的 `x-request-id`、当前 trace 的 `traceparent` 与配置的 User-Agent，调用方显式设置的同名 header 优先。

use crate::serve;
use axum::http::HeaderMap;
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, RequestContext, TraceContext};
use kxed_plugin_http_client::{AppCtxHttp, FakeResponse, HttpClientPlugin, HttpFake, Method};
use std::sync::{Arc, Mutex};

const RATE: &str = "https://api.example.com/rate";

fn rate_fake() -> HttpFake {
    HttpFake::new()
        .route(Method::GET, RATE, |_| {
            FakeResponse::json(&serde_json::json!({ "usd": 7.1 }))
        })
        .prevent_stray()
}

#[tokio::test]
async fn the_request_id_follows_the_call_unless_the_caller_sets_one() {
    let fake = rate_fake();
    let mut running = PluginHarness::new()
        .state(fake.clone())
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::with_request(RequestContext::new("req-42", running.app_state()));
    ctx.http().unwrap().get(RATE).send().await.unwrap();
    ctx.http()
        .unwrap()
        .get(RATE)
        .header("x-request-id", "chosen-by-caller")
        .send()
        .await
        .unwrap();
    AppCtx::new(running.app_state())
        .http()
        .unwrap()
        .get(RATE)
        .send()
        .await
        .unwrap();
    let ids: Vec<Option<String>> = fake
        .sent()
        .iter()
        .map(|sent| sent.header("x-request-id").map(str::to_owned))
        .collect();
    assert_eq!(
        ids,
        [
            Some("req-42".to_owned()),
            Some("chosen-by-caller".to_owned()),
            None
        ]
    );
    running.shutdown().await.unwrap();
}

fn current_trace() -> Option<TraceContext> {
    Some(TraceContext {
        trace_id: [0x4b; 16],
        span_id: [0x0a; 8],
        flags: 1,
    })
}

fn no_span(_: &TraceContext, _: &'static str) -> tracing::Span {
    tracing::Span::none()
}

/// trace hook 进程内只能安装一次；本文件只有这一处安装，不断言其他用例里没有 `traceparent`。
#[tokio::test]
async fn the_current_trace_is_sent_as_a_w3c_traceparent() {
    kxed_core::trace::install(current_trace, no_span);
    let fake = rate_fake();
    kxed_plugin_http_client::HttpClient::fake(&fake)
        .get(RATE)
        .send()
        .await
        .unwrap();
    let sent = fake.sent();
    assert_eq!(
        sent[0].header("traceparent"),
        Some("00-4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b-0a0a0a0a0a0a0a0a-01")
    );
}

#[tokio::test]
async fn the_configured_user_agent_reaches_the_upstream() {
    let seen = Arc::new(Mutex::new(None));
    let record = seen.clone();
    let upstream = serve(Router::new().fallback(move |headers: HeaderMap| {
        let agent = headers
            .get("user-agent")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        *record.lock().unwrap() = agent;
        async { "ok" }
    }))
    .await;
    let mut running = PluginHarness::new()
        .config_override("http_client.user_agent", "billing/2.1")
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .unwrap();
    let body = AppCtx::new(running.app_state())
        .http()
        .unwrap()
        .get(&format!("{upstream}/ping"))
        .text()
        .await
        .unwrap();
    assert_eq!(body, "ok");
    assert_eq!(seen.lock().unwrap().as_deref(), Some("billing/2.1"));
    running.shutdown().await.unwrap();
}
