//! 期限受 `AppCtx::deadline()` 剩余时间约束：已用完时不发出，剩余比配置短时按剩余计时，退避等不完时停止重发。

use crate::{serve, Upstream};
use axum::http::StatusCode;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT};
use kxed_core::{AppCtx, AppErr, CallFailure, FailureClass, RequestContext};
use kxed_plugins::http_client::{AppCtxHttp, HttpClientError, HttpClientPlugin};
use std::time::{Duration, Instant};

const REMAINING: Duration = Duration::from_millis(200);
const LONG_BACKOFF: Duration = Duration::from_millis(400);
const PAUSE: Duration = Duration::from_millis(1);

/// 配置期限取上限 300s，远长于 `EVENT_LIMIT`：调用在守护上限内结束只能是剩余期限起了作用。
async fn running() -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("http_client.timeout", "300s")
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .unwrap()
}

fn ctx_by(running: &RunningPluginHarness, deadline: Instant) -> AppCtx {
    AppCtx::with_request(RequestContext::with_deadline(
        "req-deadline",
        running.app_state(),
        deadline,
    ))
}

#[tokio::test]
async fn a_spent_deadline_sends_nothing_and_maps_to_503() {
    let mut running = running().await;
    let upstream = Upstream::answering(StatusCode::OK, "{}").await;
    let ctx = ctx_by(&running, Instant::now());
    let error = ctx
        .http()
        .unwrap()
        .get(&upstream.url("/rate"))
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(error, HttpClientError::DeadlineExceeded { .. }),
        "{error}"
    );
    assert_eq!(upstream.hits(), 0);
    assert_eq!(error.class(), FailureClass::NotExecuted);
    let app = AppErr::from(error);
    assert_eq!(
        (app.status().as_u16(), app.code()),
        (503, Some("http_client_deadline_exceeded"))
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_remaining_time_bounds_an_attempt_below_the_configured_timeout() {
    let mut running = running().await;
    let silent = serve(Router::new().fallback(|| async {
        std::future::pending::<()>().await;
        "never"
    }))
    .await;
    let ctx = ctx_by(&running, Instant::now() + REMAINING);
    let call = ctx.http().unwrap().get(&format!("{silent}/rate")).send();
    let error = tokio::time::timeout(EVENT_LIMIT, call)
        .await
        .expect("the remaining request time ends the call long before http_client.timeout")
        .unwrap_err();
    assert!(matches!(error, HttpClientError::Timeout { .. }), "{error}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_backoff_longer_than_the_remaining_time_stops_the_retries() {
    let mut running = running().await;
    let upstream = Upstream::answering(StatusCode::SERVICE_UNAVAILABLE, "").await;
    let ctx = ctx_by(&running, Instant::now() + REMAINING);
    let response = ctx
        .http()
        .unwrap()
        .get(&upstream.url("/rate"))
        .retry(5, LONG_BACKOFF)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(upstream.hits(), 1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn retries_continue_while_the_request_has_time_left() {
    let mut running = running().await;
    let upstream = Upstream::answering(StatusCode::SERVICE_UNAVAILABLE, "").await;
    let ctx = ctx_by(&running, Instant::now() + EVENT_LIMIT);
    let response = ctx
        .http()
        .unwrap()
        .get(&upstream.url("/rate"))
        .retry(3, PAUSE)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(upstream.hits(), 3);
    running.shutdown().await.unwrap();
}

/// Task 经 `AppCtx::with_deadline` 带截止时刻，没有 request scope 也按剩余时间约束。
#[tokio::test]
async fn a_deadline_without_a_request_bounds_the_call_too() {
    let mut running = running().await;
    let upstream = Upstream::answering(StatusCode::OK, "{}").await;
    let ctx = AppCtx::new(running.app_state()).with_deadline(Instant::now());
    let error = ctx
        .http()
        .unwrap()
        .get(&upstream.url("/rate"))
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(error, HttpClientError::DeadlineExceeded { .. }),
        "{error}"
    );
    assert_eq!(upstream.hits(), 0);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_context_without_a_deadline_uses_the_configured_timeout() {
    let mut running = running().await;
    let upstream = Upstream::answering(StatusCode::OK, r#"{"usd":7.1}"#).await;
    let http = AppCtx::new(running.app_state()).http().unwrap();
    let rate: serde_json::Value = http
        .get(&upstream.url("/rate"))
        .receive_json()
        .await
        .unwrap();
    assert_eq!(rate["usd"], 7.1);
    running.shutdown().await.unwrap();
}
