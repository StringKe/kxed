//! Resident 错误到 HTTP 映射合同：仅当 `class()` 为 `NotExecuted` 时映射为 `503`，可能已执行的结局绝不返回 `503`，业务错误透传自身的 `AppErr` 状态码与错误码。

use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use kxed_runtime::resident::{ResidentCallError, ResidentError, ResidentIdError};
use std::time::Duration;

type CallError = ResidentCallError<AppErr>;

const FRAMEWORK: [(CallError, StatusCode, &str, FailureClass); 12] = [
    (
        ResidentCallError::Unavailable,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_unavailable",
        FailureClass::NotExecuted,
    ),
    (
        ResidentCallError::Busy,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_busy",
        FailureClass::NotExecuted,
    ),
    (
        ResidentCallError::Superseded,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_superseded",
        FailureClass::NotExecuted,
    ),
    (
        ResidentCallError::Closed,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_closed",
        FailureClass::NotExecuted,
    ),
    (
        ResidentCallError::Timeout,
        StatusCode::GATEWAY_TIMEOUT,
        "resident_timeout",
        FailureClass::Indeterminate,
    ),
    (
        ResidentCallError::Interrupted,
        StatusCode::BAD_GATEWAY,
        "resident_interrupted",
        FailureClass::Indeterminate,
    ),
    (
        ResidentCallError::ReplyUndeliverable,
        StatusCode::BAD_GATEWAY,
        "resident_reply_undeliverable",
        FailureClass::Indeterminate,
    ),
    (
        ResidentCallError::TooLarge,
        StatusCode::PAYLOAD_TOO_LARGE,
        "resident_too_large",
        FailureClass::Settled,
    ),
    (
        ResidentCallError::Codec,
        StatusCode::INTERNAL_SERVER_ERROR,
        "resident_codec_failed",
        FailureClass::Settled,
    ),
    (
        ResidentCallError::NotRegistered,
        StatusCode::SERVICE_UNAVAILABLE,
        "resident_not_registered",
        FailureClass::NotExecuted,
    ),
    (
        ResidentCallError::Panic,
        StatusCode::INTERNAL_SERVER_ERROR,
        "resident_panic",
        FailureClass::Indeterminate,
    ),
    (
        ResidentCallError::InvalidId(ResidentIdError::Empty),
        StatusCode::BAD_REQUEST,
        "resident_invalid_id",
        FailureClass::Settled,
    ),
];

#[test]
fn every_framework_outcome_has_one_status_code_and_failure_class() {
    for (error, status, code, class) in FRAMEWORK {
        assert_eq!(error.class(), class, "{error:?}");
        assert_eq!(
            error.may_have_executed(),
            class == FailureClass::Indeterminate,
            "{error:?}"
        );
        let message = error.to_string();
        let app = AppErr::from(error.clone());
        assert_eq!(app.status(), status, "{error:?}");
        assert_eq!(app.code(), Some(code), "{error:?}");
        assert_eq!(app.to_string(), message);
        assert_eq!(
            class == FailureClass::NotExecuted,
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
    let activate = CallError::Activate(AppErr::internal(""));
    assert!(activate.may_have_executed());
    assert_eq!(activate.class(), FailureClass::Indeterminate);

    let conflict = AppErr::new(StatusCode::CONFLICT, "seat taken").with_code("seat_taken");
    let mapped = AppErr::from(ResidentCallError::Business(conflict.clone()));
    assert_eq!(mapped.status(), StatusCode::CONFLICT);
    assert_eq!(mapped.code(), Some("seat_taken"));
    let mapped = AppErr::from(ResidentCallError::Activate(conflict));
    assert_eq!(mapped.code(), Some("seat_taken"));
}

#[test]
fn resident_errors_map_to_503_only_when_not_executed() {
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
            "resident_not_declared",
        ),
        (
            ResidentError::InvalidId(ResidentIdError::Empty),
            StatusCode::BAD_REQUEST,
            "resident_invalid_id",
        ),
    ];
    for (error, status, code) in cases {
        let app = AppErr::from(error);
        assert_eq!(app.status(), status, "{error:?}");
        assert_eq!(app.code(), Some(code), "{error:?}");
        assert_eq!(
            error.class() == FailureClass::NotExecuted,
            status == StatusCode::SERVICE_UNAVAILABLE
        );
    }
}

/// 业务错误为 `AppErr` 时走 Resident 载荷的 CBOR 编码，code、退避与 detail 都要到达调用方。
#[test]
fn a_business_app_err_keeps_its_fields_across_the_resident_payload_encoding() {
    let original = AppErr::new(StatusCode::CONFLICT, "seat taken")
        .with_code("seat_taken")
        .with_retry_after(Duration::from_secs(3))
        .with_detail("seat", "12");
    let mut bytes = Vec::new();
    ciborium::ser::into_writer(&original, &mut bytes).expect("encodes");
    let decoded: AppErr = ciborium::de::from_reader(bytes.as_slice()).expect("decodes");
    let mapped = AppErr::from(ResidentCallError::Business(decoded));
    assert_eq!(mapped.status(), StatusCode::CONFLICT);
    assert_eq!(mapped.code(), Some("seat_taken"));
    assert_eq!(mapped.retry_after(), Some(Duration::from_secs(3)));
    assert_eq!(mapped.detail("seat"), Some("12"));
    assert_eq!(mapped.to_string(), "seat taken");
}
