//! Resident 错误到 HTTP 的合同：503 当且仅当 `is_retryable()`，可能已执行的结局不是 503，
//! 业务错误按业务自己的 `AppErr` 透传 status 与 code。

use kxed_core::{AppErr, CallFailure, StatusCode};
use kxed_resident::{
    decode_bounded, encode_bounded, ResidentCallError, ResidentError, WIRE_MAX_PAYLOAD,
};
use std::time::Duration;

type CallError = ResidentCallError<AppErr>;

const FRAMEWORK: [(CallError, StatusCode, &str, bool, bool); 11] = [
    (
        ResidentCallError::Unavailable,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_unavailable",
        true,
        false,
    ),
    (
        ResidentCallError::Busy,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_busy",
        true,
        false,
    ),
    (
        ResidentCallError::Superseded,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_superseded",
        true,
        false,
    ),
    (
        ResidentCallError::Closed,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_closed",
        true,
        false,
    ),
    (
        ResidentCallError::Timeout,
        StatusCode::GATEWAY_TIMEOUT,
        "resident_timeout",
        false,
        true,
    ),
    (
        ResidentCallError::Interrupted,
        StatusCode::BAD_GATEWAY,
        "resident_interrupted",
        false,
        true,
    ),
    (
        ResidentCallError::ReplyUndeliverable,
        StatusCode::BAD_GATEWAY,
        "resident_reply_undeliverable",
        false,
        true,
    ),
    (
        ResidentCallError::TooLarge,
        StatusCode::PAYLOAD_TOO_LARGE,
        "resident_too_large",
        false,
        false,
    ),
    (
        ResidentCallError::Codec,
        StatusCode::INTERNAL_SERVER_ERROR,
        "resident_codec",
        false,
        false,
    ),
    (
        ResidentCallError::NotRegistered,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_not_registered",
        true,
        false,
    ),
    (
        ResidentCallError::Panic,
        StatusCode::INTERNAL_SERVER_ERROR,
        "resident_panic",
        false,
        true,
    ),
];

#[test]
fn every_framework_outcome_has_one_status_code_and_retry_class() {
    for (error, status, code, retryable, executed) in FRAMEWORK {
        assert_eq!(error.is_retryable(), retryable, "{error:?}");
        assert_eq!(error.may_have_executed(), executed, "{error:?}");
        assert!(!(retryable && executed), "{error:?}");
        let message = error.to_string();
        let app = AppErr::from(error.clone());
        assert_eq!(app.status(), status, "{error:?}");
        assert_eq!(app.code(), Some(code), "{error:?}");
        assert_eq!(app.to_string(), message);
        assert_eq!(
            retryable,
            status == StatusCode::SERVICE_UNAVAILABLE,
            "{error:?}"
        );
    }
}

/// `Score` 这类不幂等调用：owner 可能已执行的结局不能映射成可重试的 503。
#[test]
fn a_call_that_may_have_executed_is_never_a_retryable_503() {
    for (error, status, ..) in FRAMEWORK {
        if error.may_have_executed() {
            assert_ne!(status, StatusCode::SERVICE_UNAVAILABLE, "{error:?}");
        }
    }
    assert_eq!(
        AppErr::from(CallError::Superseded).status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[test]
fn business_and_activation_errors_pass_through_the_business_mapping() {
    let business = AppErr::from(CallError::Business(AppErr::from("seat taken")));
    assert_eq!(business.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(business.code(), None);
    assert_eq!(business.to_string(), "internal error");
    assert!(CallError::Business(AppErr::internal("")).may_have_executed());
    assert!(!CallError::Activate(AppErr::internal("")).may_have_executed());
    assert!(!CallError::Activate(AppErr::internal("")).is_retryable());

    let conflict = AppErr::new(StatusCode::CONFLICT, "seat taken").with_code("seat_taken");
    let mapped = AppErr::from(ResidentCallError::Business(conflict.clone()));
    assert_eq!(mapped.status(), StatusCode::CONFLICT);
    assert_eq!(mapped.code(), Some("seat_taken"));
    let mapped = AppErr::from(ResidentCallError::Activate(conflict));
    assert_eq!(mapped.code(), Some("seat_taken"));
}

#[test]
fn resident_errors_map_to_503_only_when_retryable() {
    let cases = [
        (
            ResidentError::Closed,
            StatusCode::SERVICE_UNAVAILABLE,
            "resident_closed",
        ),
        (
            ResidentError::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            "resident_unavailable",
        ),
        (
            ResidentError::Busy,
            StatusCode::SERVICE_UNAVAILABLE,
            "resident_busy",
        ),
        (
            ResidentError::NotRegistered,
            StatusCode::INTERNAL_SERVER_ERROR,
            "resident_not_registered",
        ),
    ];
    for (error, status, code) in cases {
        let app = AppErr::from(error);
        assert_eq!(app.status(), status, "{error:?}");
        assert_eq!(app.code(), Some(code), "{error:?}");
        assert_eq!(
            error.is_retryable(),
            status == StatusCode::SERVICE_UNAVAILABLE
        );
    }
}

/// 业务错误为 `AppErr` 时走 Resident wire 的同一编码，code、退避与 detail 都要到达调用方。
#[test]
fn a_business_app_err_keeps_its_fields_across_the_resident_wire() {
    let original = AppErr::new(StatusCode::CONFLICT, "seat taken")
        .with_code("seat_taken")
        .with_retry_after(Duration::from_secs(3))
        .with_detail("seat", "12");
    let bytes = encode_bounded(&original, WIRE_MAX_PAYLOAD).expect("encodes");
    let decoded: AppErr = decode_bounded(&bytes).expect("decodes");
    let mapped = AppErr::from(ResidentCallError::Business(decoded));
    assert_eq!(mapped.status(), StatusCode::CONFLICT);
    assert_eq!(mapped.code(), Some("seat_taken"));
    assert_eq!(mapped.retry_after(), Some(Duration::from_secs(3)));
    assert_eq!(mapped.detail("seat"), Some("12"));
    assert_eq!(mapped.to_string(), "seat taken");
}
