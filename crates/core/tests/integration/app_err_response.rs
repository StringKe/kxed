use axum::body::to_bytes;
use axum::http::header::{CONTENT_TYPE, RETRY_AFTER};
use axum::response::{IntoResponse, Response};
use kxed_core::{AppErr, FieldViolation, StatusCode};
use std::time::Duration;

async fn body(response: Response) -> Vec<u8> {
    to_bytes(response.into_body(), 4096)
        .await
        .expect("body")
        .to_vec()
}

#[tokio::test]
async fn an_error_without_code_or_detail_stays_plain_text() {
    let response = AppErr::new(StatusCode::CONFLICT, "slot is taken").into_response();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(response.headers()[CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/plain"));
    assert_eq!(body(response).await, b"slot is taken");
}

#[tokio::test]
async fn code_and_details_are_flattened_into_one_json_object() {
    let error = AppErr::new(
        StatusCode::GATEWAY_TIMEOUT,
        "task commit outcome is unknown",
    )
    .with_code("commit_unknown")
    .with_detail("task_id", "42");
    assert_eq!(error.code(), Some("commit_unknown"));
    assert_eq!(error.detail("task_id"), Some("42"));
    let response = error.into_response();
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(response.headers()[CONTENT_TYPE], "application/json");
    assert!(response.headers().get(RETRY_AFTER).is_none());
    let value: serde_json::Value = serde_json::from_slice(&body(response).await).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "error": "commit_unknown",
            "message": "task commit outcome is unknown",
            "task_id": "42"
        })
    );
}

#[tokio::test]
async fn a_detail_without_code_is_json_without_an_error_field() {
    let response = AppErr::new(StatusCode::BAD_REQUEST, "bad field")
        .with_detail("field", "name")
        .into_response();
    let value: serde_json::Value = serde_json::from_slice(&body(response).await).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"message": "bad field", "field": "name"})
    );
}

#[test]
fn retry_after_rounds_up_to_whole_seconds_on_any_status() {
    let limited = AppErr::new(StatusCode::TOO_MANY_REQUESTS, "slow down")
        .with_retry_after(Duration::from_millis(1500));
    assert_eq!(limited.retry_after(), Some(Duration::from_secs(2)));
    assert_eq!(limited.into_response().headers()[RETRY_AFTER], "2");

    let instant = AppErr::new(StatusCode::TOO_MANY_REQUESTS, "x").with_retry_after(Duration::ZERO);
    assert_eq!(instant.retry_after(), Some(Duration::from_secs(1)));
}

#[test]
fn a_503_defaults_to_one_second_unless_set() {
    let unset = AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy");
    assert_eq!(unset.retry_after(), None);
    assert_eq!(unset.into_response().headers()[RETRY_AFTER], "1");

    let set = AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy")
        .with_retry_after(Duration::from_secs(30));
    assert_eq!(set.into_response().headers()[RETRY_AFTER], "30");

    let missing = AppErr::new(StatusCode::NOT_FOUND, "missing").into_response();
    assert!(missing.headers().get(RETRY_AFTER).is_none());
}

#[test]
fn every_field_survives_a_wire_round_trip() {
    let error = AppErr::new(StatusCode::CONFLICT, "version moved")
        .with_code("stale_version")
        .with_retry_after(Duration::from_secs(5))
        .with_detail("expected", "7")
        .with_violation(FieldViolation::new(
            "title",
            "length_max",
            vec![("max", "200".to_owned())],
            "too long",
        ));
    let encoded = serde_json::to_vec(&error).unwrap();
    let decoded: AppErr = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded.status(), StatusCode::CONFLICT);
    assert_eq!(decoded.to_string(), "version moved");
    assert_eq!(decoded.code(), Some("stale_version"));
    assert_eq!(decoded.retry_after(), Some(Duration::from_secs(5)));
    assert_eq!(decoded.detail("expected"), Some("7"));
    assert_eq!(decoded.field_errors(), error.field_errors());
    assert_eq!(decoded.violations(), error.violations());
}

#[tokio::test]
async fn violations_are_written_beside_fields() {
    let error = AppErr::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "request validation failed",
    )
    .with_code("validation_failed")
    .with_violation(FieldViolation::new(
        "title",
        "length_max",
        vec![("max", "200".to_owned())],
        "too long",
    ));
    let body: serde_json::Value =
        serde_json::from_slice(&body(error.into_response()).await).unwrap();
    assert_eq!(body["fields"]["title"][0], "too long");
    assert_eq!(
        body["violations"][0],
        serde_json::json!({"field": "title", "rule": "length_max", "params": {"max": "200"}, "message": "too long"})
    );
}

#[test]
fn a_reserved_detail_key_or_invalid_status_is_rejected_on_decode() {
    let reserved = serde_json::json!([409, "x", null, null, [["violations", "y"]], [], [], null]);
    assert!(serde_json::from_value::<AppErr>(reserved).is_err());
    let status = serde_json::json!([42, "x", null, null, [], [], [], null]);
    assert!(serde_json::from_value::<AppErr>(status).is_err());
}
