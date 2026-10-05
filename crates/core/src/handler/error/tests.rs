use super::AppErr;
use crate::Reject;
use axum::http::header::RETRY_AFTER;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use std::io::ErrorKind;

#[test]
fn service_unavailable_responses_carry_retry_after() {
    for reject in [Reject::Busy, Reject::Closed, Reject::PeerDead] {
        let response = AppErr::from(reject).into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers().get(RETRY_AFTER).unwrap(), "1");
    }
    let response = AppErr::from(Reject::NoRoute).into_response();
    assert!(response.headers().get(RETRY_AFTER).is_none());
}

/// 日志限频不改变响应：同一类错误连续发生时每次都是不带原文的 500。
#[test]
fn rate_limited_io_and_config_errors_still_answer_internal_error() {
    for _ in 0..3 {
        let io = AppErr::from(std::io::Error::new(ErrorKind::StorageFull, "/data/x"));
        assert_eq!(io.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(io.to_string(), "internal error");
        let config = AppErr::from(crate::ConfigError::Unavailable);
        assert_eq!(config.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(config.to_string(), "internal error");
    }
}

#[test]
fn string_conversions_and_internal_hide_the_text_from_the_response() {
    let leaked = "db password=hunter2 at 10.0.0.7";
    for error in [
        AppErr::from(leaked.to_owned()),
        AppErr::from(leaked),
        AppErr::internal(leaked),
    ] {
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.to_string(), "internal error");
        assert_eq!(error.code(), None);
    }
}

#[test]
fn an_explicit_internal_status_keeps_its_public_message() {
    let error = AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "search failed");
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.to_string(), "search failed");
}

#[test]
fn a_repeated_detail_key_keeps_only_the_last_value() {
    let error = AppErr::new(StatusCode::CONFLICT, "x")
        .with_detail("task_id", "1")
        .with_detail("task_id", "2");
    assert_eq!(error.detail("task_id"), Some("2"));
    assert_eq!(error.detail("missing"), None);
}

#[test]
fn the_error_code_travels_on_the_response_extensions() {
    let coded = AppErr::internal("billing backend failed")
        .with_code("billing_down")
        .into_response();
    let code = coded.extensions().get::<super::AppErrCode>().unwrap();
    assert_eq!(code.as_str(), "billing_down");

    let plain = AppErr::internal("plain").into_response();
    assert!(plain.extensions().get::<super::AppErrCode>().is_none());
}
