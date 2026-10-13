//! 失败分类表逐项：每种结局的 `class()`、`may_have_executed()`，以及转成 `AppErr` 后的状态码与 code。

use crate::{client, refused_url, serve, Upstream};
use axum::http::StatusCode;
use axum::Router;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_plugin_http_client::{OutboundErr, MAX_RESPONSE_BYTES};
use serde_json::Value;
use std::time::Duration;

const QUICK: Duration = Duration::from_millis(300);

fn outcome(error: OutboundErr) -> (FailureClass, bool, u16, String) {
    let class = error.class();
    let executed = error.may_have_executed();
    let app = AppErr::from(error);
    assert_eq!(
        CallFailure::class(&app),
        class,
        "AppErr keeps the recorded class"
    );
    assert_eq!(app.may_have_executed(), executed);
    let code = app
        .code()
        .expect("every outbound failure has a code")
        .to_owned();
    (class, executed, app.status().as_u16(), code)
}

fn expected(
    class: FailureClass,
    executed: bool,
    status: u16,
    code: &str,
) -> (FailureClass, bool, u16, String) {
    (class, executed, status, code.to_owned())
}

#[tokio::test]
async fn a_refused_connection_was_not_executed_and_maps_to_503() {
    let error = client(QUICK)
        .get(&refused_url().await)
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, OutboundErr::Connect { .. }), "{error}");
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::NotExecuted,
            false,
            503,
            "outbound_unavailable"
        )
    );
}

#[tokio::test]
async fn an_upstream_503_was_not_executed_and_maps_to_503() {
    let upstream = Upstream::answering(StatusCode::SERVICE_UNAVAILABLE, "busy").await;
    let error = client(QUICK)
        .get(&upstream.url("/rate"))
        .json::<Value>()
        .await
        .unwrap_err();
    assert_eq!(error.status(), Some(StatusCode::SERVICE_UNAVAILABLE));
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::NotExecuted,
            false,
            503,
            "outbound_unavailable"
        )
    );
}

#[tokio::test]
async fn other_upstream_5xx_are_indeterminate_and_map_to_502() {
    let upstream = Upstream::answering(StatusCode::INTERNAL_SERVER_ERROR, "boom").await;
    let error = client(QUICK)
        .get(&upstream.url("/rate"))
        .json::<Value>()
        .await
        .unwrap_err();
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Indeterminate,
            true,
            502,
            "outbound_server_error"
        )
    );
}

#[tokio::test]
async fn upstream_4xx_are_settled_keep_their_status_and_expose_the_body() {
    let upstream = Upstream::answering(StatusCode::NOT_FOUND, "no such rate").await;
    let error = client(QUICK)
        .get(&upstream.url("/rate"))
        .text()
        .await
        .unwrap_err();
    assert_eq!(
        error.response().map(|response| response.text()),
        Some("no such rate".to_owned())
    );
    assert_eq!(
        outcome(error),
        expected(FailureClass::Settled, false, 404, "outbound_rejected")
    );
}

#[tokio::test]
async fn send_returns_any_status_without_turning_it_into_an_error() {
    let upstream = Upstream::answering(StatusCode::NOT_FOUND, "no such rate").await;
    let response = client(QUICK)
        .get(&upstream.url("/rate"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(response.text(), "no such rate");
    assert!(response.error_for_status().is_err());
}

#[tokio::test]
async fn a_silent_upstream_times_out_as_indeterminate_and_maps_to_504() {
    let silent = serve(Router::new().fallback(|| async {
        std::future::pending::<()>().await;
        "never"
    }))
    .await;
    let error = client(QUICK)
        .get(&format!("{silent}/rate"))
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, OutboundErr::Timeout { .. }), "{error}");
    assert_eq!(
        outcome(error),
        expected(FailureClass::Indeterminate, true, 504, "outbound_timeout")
    );
}

#[tokio::test]
async fn an_unexpected_body_is_settled_after_execution_and_maps_to_502() {
    let upstream = Upstream::answering(StatusCode::OK, "not json").await;
    let error = client(QUICK)
        .get(&upstream.url("/rate"))
        .json::<Value>()
        .await
        .unwrap_err();
    assert!(matches!(error, OutboundErr::Decode { .. }), "{error}");
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Settled,
            true,
            502,
            "outbound_invalid_response"
        )
    );
}

#[tokio::test]
async fn an_oversized_body_is_refused_after_execution() {
    let large =
        serve(Router::new().fallback(|| async { vec![b'x'; MAX_RESPONSE_BYTES + 1] })).await;
    let error = client(QUICK.saturating_mul(10))
        .get(&format!("{large}/export"))
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, OutboundErr::TooLarge { .. }), "{error}");
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Settled,
            true,
            502,
            "outbound_response_too_large"
        )
    );
}

#[tokio::test]
async fn an_invalid_url_is_never_sent_and_maps_to_500() {
    let error = client(QUICK).get("not a url").send().await.unwrap_err();
    assert!(
        matches!(error, OutboundErr::InvalidRequest { .. }),
        "{error}"
    );
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Settled,
            false,
            500,
            "outbound_invalid_request"
        )
    );
}

#[tokio::test]
async fn the_response_body_hides_the_upstream_address_that_logs_keep() {
    let url = refused_url().await;
    let error = client(QUICK)
        .get(&format!("{url}internal/rate?token=secret"))
        .send()
        .await
        .unwrap_err();
    let logged = error.to_string();
    assert!(
        logged.contains("GET 127.0.0.1:")
            && logged.contains("/internal/rate")
            && !logged.contains("secret"),
        "{logged}"
    );
    let public = AppErr::from(error).to_string();
    assert!(!public.contains("127.0.0.1"), "{public}");
}
