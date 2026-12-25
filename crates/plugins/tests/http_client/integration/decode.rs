//! `json()` 也能用在非 2xx 回包上：对方拒绝的 4xx 没有执行，5xx 仍是结果未知，只有 2xx 解不开才算已执行。

use crate::{Upstream, client};
use kxed_core::http::StatusCode;
use kxed_core::{CallFailure, FailureClass};
use kxed_plugins::http_client::HttpClientError;
use serde_json::Value;
use std::time::Duration;

async fn decode_failure(status: StatusCode) -> HttpClientError {
    let upstream = Upstream::answering(status, "not json").await;
    let error = client(Duration::from_millis(300))
        .get(&upstream.url("/rate"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .unwrap_err();
    assert!(matches!(error, HttpClientError::Decode { .. }), "{error}");
    error
}

#[tokio::test]
async fn a_decode_failure_on_a_2xx_body_means_the_upstream_executed() {
    let error = decode_failure(StatusCode::OK).await;
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(error.may_have_executed());
}

#[tokio::test]
async fn a_decode_failure_on_a_4xx_body_was_rejected_not_executed() {
    let error = decode_failure(StatusCode::NOT_FOUND).await;
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.may_have_executed());
}

#[tokio::test]
async fn a_decode_failure_on_a_5xx_body_follows_the_status_classification() {
    let error = decode_failure(StatusCode::INTERNAL_SERVER_ERROR).await;
    assert_eq!(error.class(), FailureClass::Indeterminate);
    assert!(error.may_have_executed());
    let error = decode_failure(StatusCode::SERVICE_UNAVAILABLE).await;
    assert_eq!(error.class(), FailureClass::NotExecuted);
    assert!(!error.may_have_executed());
}
