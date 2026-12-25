use kxed_core::http::body::to_bytes;
use kxed_core::http::header::{CONTENT_TYPE, RETRY_AFTER};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::{AppErr, FieldViolation, StatusCode};
use proptest::prelude::*;
use std::time::Duration;

async fn body(response: Response) -> Vec<u8> {
    to_bytes(response.into_body(), 4096)
        .await
        .expect("body")
        .to_vec()
}

#[tokio::test]
async fn an_error_without_code_is_the_same_json_body_with_the_fallback_code() {
    let response = AppErr::new(StatusCode::CONFLICT, "slot is taken").into_response();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(response.headers()[CONTENT_TYPE], "application/json");
    let value: serde_json::Value = serde_json::from_slice(&body(response).await).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"error": "app_error", "message": "slot is taken", "status": 409})
    );
}

#[tokio::test]
async fn code_and_details_are_written_into_the_error_body() {
    let error = AppErr::new(
        StatusCode::GATEWAY_TIMEOUT,
        "task commit outcome is unknown",
    )
    .with_code("task_commit_unknown")
    .with_detail("task_id", "42");
    assert_eq!(error.code(), Some("task_commit_unknown"));
    assert_eq!(error.detail("task_id"), Some("42"));
    let response = error.into_response();
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(response.headers()[CONTENT_TYPE], "application/json");
    assert!(response.headers().get(RETRY_AFTER).is_none());
    let value: serde_json::Value = serde_json::from_slice(&body(response).await).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "error": "task_commit_unknown",
            "message": "task commit outcome is unknown",
            "status": 504,
            "details": {"task_id": "42"}
        })
    );
}

#[test]
fn the_error_body_round_trips_every_field_including_the_failure_class() {
    let error = AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "write outcome unknown")
        .with_code("write_unknown")
        .with_failure(&AppErr::invariant("settled"))
        .with_retry_after(Duration::from_secs(3))
        .with_detail("order_id", "o-1")
        .with_field_error("note", "too short")
        .with_field_error("title", "plain")
        .with_violation(
            FieldViolation::new("title", "length_max", "too long").with_param("max", "9"),
        );
    let body = serde_json::to_value(error.body()).unwrap();
    let decoded = AppErr::from_body(StatusCode::INTERNAL_SERVER_ERROR, &body);
    assert_eq!(decoded.body(), error.body());
    assert_eq!(
        kxed_core::CallFailure::class(&decoded),
        kxed_core::CallFailure::class(&error)
    );
}

proptest! {
    #[test]
    fn validation_messages_round_trip_in_field_order(
        entries in prop::collection::vec((0..4u8, 0..4u8, any::<bool>()), 0..64),
    ) {
        let mut error = AppErr::unprocessable("invalid");
        for (key, value, structured) in entries {
            let (field, message) = (key.to_string(), format!("错{value}"));
            error = if structured {
                error.with_violation(FieldViolation::new(field, "required", message)
                    .with_param("key", key.to_string()))
            } else {
                error.with_field_error(field, message)
            };
        }
        let body = error.body();
        let decoded = AppErr::from_error_body(body.clone());
        prop_assert_eq!(decoded.body(), body);
        prop_assert_eq!(decoded.violations(), error.violations());
    }

    #[test]
    fn partial_error_bodies_keep_max_multiplicity_per_message(
        plain in prop::collection::vec(0u8..4, 0..32),
        rules in prop::collection::vec(0u8..4, 0..32),
    ) {
        let mut error = AppErr::unprocessable("invalid");
        for value in &rules {
            error = error.with_violation(FieldViolation::new("x", "rule", value.to_string()));
        }
        let mut body = error.body();
        body.fields.insert("x".into(), plain.iter().map(u8::to_string).collect());
        let decoded = AppErr::from_error_body(body);
        prop_assert_eq!(decoded.violations(), error.violations());
        for value in 0..4 {
            let count = |items: &[u8]| items.iter().filter(|v| **v == value).count();
            let message = value.to_string();
            let actual = decoded.field_errors().iter().filter(|(_, m)| *m == message).count();
            prop_assert_eq!(actual, count(&plain).max(count(&rules)));
        }
    }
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
        .with_violation(
            FieldViolation::new("title", "length_max", "too long").with_param("max", "200"),
        );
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
    .with_violation(
        FieldViolation::new("title", "length_max", "too long").with_param("max", "200"),
    );
    let body: serde_json::Value =
        serde_json::from_slice(&body(error.into_response()).await).unwrap();
    assert_eq!(body["fields"]["title"][0], "too long");
    assert_eq!(
        body["violations"][0],
        serde_json::json!({"field": "title", "rule": "length_max", "params": {"max": "200"}, "message": "too long"})
    );
}

#[test]
fn an_invalid_status_is_rejected_on_decode() {
    let status = serde_json::json!([42, "x", null, null, [], [], [], null]);
    assert!(serde_json::from_value::<AppErr>(status).is_err());
}
