//! 失败分类表逐项：每种结局的 `class()`、`may_have_executed()`，以及转成 `AppErr` 后的状态码与 code。

use crate::{client, refused_url, serve, Upstream};
use axum::http::StatusCode;
use axum::Router;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_plugins::http_client::{HttpClientError, MAX_RESPONSE_BYTES};
use serde_json::Value;
use std::time::Duration;

const QUICK: Duration = Duration::from_millis(300);

fn outcome(error: HttpClientError) -> (FailureClass, bool, u16, String) {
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
    assert!(matches!(error, HttpClientError::Connect { .. }), "{error}");
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::NotExecuted,
            false,
            503,
            "http_client_unavailable"
        )
    );
}

#[tokio::test]
async fn an_upstream_503_was_not_executed_and_maps_to_503() {
    let upstream = Upstream::answering(StatusCode::SERVICE_UNAVAILABLE, "busy").await;
    let error = client(QUICK)
        .get(&upstream.url("/rate"))
        .receive_json::<Value>()
        .await
        .unwrap_err();
    assert_eq!(error.status(), Some(StatusCode::SERVICE_UNAVAILABLE));
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::NotExecuted,
            false,
            503,
            "http_client_unavailable"
        )
    );
}

#[tokio::test]
async fn other_upstream_5xx_are_indeterminate_and_map_to_502() {
    let upstream = Upstream::answering(StatusCode::INTERNAL_SERVER_ERROR, "boom").await;
    let error = client(QUICK)
        .get(&upstream.url("/rate"))
        .receive_json::<Value>()
        .await
        .unwrap_err();
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Indeterminate,
            true,
            502,
            "http_client_server_error"
        )
    );
}

/// 上游的 401、403、404 是本服务调用失败：原样转出会让前端以为自己未登录、无权限或资源不存在。
#[tokio::test]
async fn upstream_4xx_are_settled_map_to_502_and_expose_the_body() {
    for status in [
        StatusCode::UNAUTHORIZED,
        StatusCode::FORBIDDEN,
        StatusCode::NOT_FOUND,
        StatusCode::UNPROCESSABLE_ENTITY,
    ] {
        let upstream = Upstream::answering(status, "no such rate").await;
        let error = client(QUICK)
            .get(&upstream.url("/rate"))
            .receive_text()
            .await
            .unwrap_err();
        assert_eq!(error.status(), Some(status));
        assert_eq!(
            error.response().map(|response| response.text()),
            Some("no such rate".to_owned())
        );
        assert_eq!(
            outcome(error),
            expected(FailureClass::Settled, false, 502, "http_client_rejected")
        );
    }
}

#[tokio::test]
async fn upstream_429_and_408_were_not_executed_and_map_to_503() {
    let limited = serve(Router::new().fallback(|| async {
        (
            StatusCode::TOO_MANY_REQUESTS,
            [("retry-after", "7")],
            "slow down",
        )
    }))
    .await;
    let error = client(QUICK)
        .get(&format!("{limited}/rate"))
        .receive_text()
        .await
        .unwrap_err();
    assert_eq!(
        error.response().and_then(|response| response.retry_after()),
        Some(Duration::from_secs(7))
    );
    let app = AppErr::from(error);
    assert_eq!(app.retry_after(), Some(Duration::from_secs(7)));
    assert_eq!(
        (CallFailure::class(&app), app.status().as_u16(), app.code()),
        (
            FailureClass::NotExecuted,
            503,
            Some("http_client_rate_limited")
        )
    );
    let upstream = Upstream::answering(StatusCode::REQUEST_TIMEOUT, "").await;
    let error = client(QUICK)
        .get(&upstream.url("/rate"))
        .receive_text()
        .await
        .unwrap_err();
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::NotExecuted,
            false,
            503,
            "http_client_unavailable"
        )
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
    assert!(matches!(error, HttpClientError::Timeout { .. }), "{error}");
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Indeterminate,
            true,
            504,
            "http_client_timeout"
        )
    );
}

#[tokio::test]
async fn an_unexpected_body_is_settled_after_execution_and_maps_to_502() {
    let upstream = Upstream::answering(StatusCode::OK, "not json").await;
    let error = client(QUICK)
        .get(&upstream.url("/rate"))
        .receive_json::<Value>()
        .await
        .unwrap_err();
    assert!(matches!(error, HttpClientError::Decode { .. }), "{error}");
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Settled,
            true,
            502,
            "http_client_invalid_response"
        )
    );
}

#[derive(Debug, serde::Deserialize)]
struct Rate {
    _usd: f64,
}

/// serde_json 的原文会带上游字段值，失败原因只保留类别与行列，日志里看不到值。
#[tokio::test]
async fn a_decode_failure_does_not_log_upstream_values() {
    let upstream = Upstream::answering(StatusCode::OK, r#"{"_usd":"tok_secret"}"#).await;
    let error = client(QUICK)
        .get(&upstream.url("/rate"))
        .receive_json::<Rate>()
        .await
        .unwrap_err();
    let logged = error.to_string();
    assert!(
        !logged.contains("tok_secret") && logged.contains("line 1"),
        "{logged}"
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
    assert!(matches!(error, HttpClientError::TooLarge { .. }), "{error}");
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Settled,
            true,
            502,
            "http_client_response_too_large"
        )
    );
}

/// 非 2xx 的超大回包截到上限，结局仍按状态码分类：500 是结果未知，不按回包过大当作已执行。
#[tokio::test]
async fn an_oversized_error_body_is_truncated_and_classified_by_its_status() {
    let large = serve(Router::new().fallback(|| async {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            vec![b'x'; MAX_RESPONSE_BYTES + 1],
        )
    }))
    .await;
    let response = client(QUICK.saturating_mul(10))
        .get(&format!("{large}/export"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.bytes().len(), MAX_RESPONSE_BYTES);
    let error = response.error_for_status().unwrap_err();
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Indeterminate,
            true,
            502,
            "http_client_server_error"
        )
    );
}

#[tokio::test]
async fn an_invalid_url_is_never_sent_and_maps_to_500() {
    let error = client(QUICK).get("not a url").send().await.unwrap_err();
    assert!(
        matches!(error, HttpClientError::InvalidRequest { .. }),
        "{error}"
    );
    assert_eq!(
        outcome(error),
        expected(
            FailureClass::Settled,
            false,
            500,
            "http_client_invalid_request"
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
