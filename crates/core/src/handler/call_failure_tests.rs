use super::call_failure::{CallFailure, FailureClass, call_failure_error_of, call_failure_status};
use crate::http::StatusCode;
use crate::{AppErr, Reject};

#[test]
fn rejects_map_by_their_failure_class() {
    let all = [
        Reject::Busy,
        Reject::Closed,
        Reject::PeerDead,
        Reject::NoRoute,
        Reject::TooLarge,
        Reject::Encode,
    ];
    for reject in all {
        let error = AppErr::from(reject);
        assert_eq!(error.code(), Some(CallFailure::code(&reject)));
        assert_eq!(
            error.status() == StatusCode::SERVICE_UNAVAILABLE,
            CallFailure::class(&reject) == FailureClass::NotExecuted,
            "{reject:?}"
        );
        assert!(!reject.may_have_executed(), "{reject:?}");
    }
    assert_eq!(
        AppErr::from(Reject::NoRoute).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        AppErr::from(Reject::TooLarge).status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        AppErr::from(Reject::Encode).status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
}

#[test]
fn class_status_and_retry_agree_for_every_status() {
    let cases = [
        (
            StatusCode::SERVICE_UNAVAILABLE,
            FailureClass::NotExecuted,
            true,
            true,
        ),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            FailureClass::Indeterminate,
            false,
            true,
        ),
        (
            StatusCode::BAD_GATEWAY,
            FailureClass::Indeterminate,
            false,
            true,
        ),
        (
            StatusCode::GATEWAY_TIMEOUT,
            FailureClass::Indeterminate,
            false,
            true,
        ),
        (StatusCode::CONFLICT, FailureClass::Settled, false, false),
        (StatusCode::NOT_FOUND, FailureClass::Settled, false, false),
    ];
    for (status, class, plain, idempotent) in cases {
        let error = AppErr::new(status, "probe");
        assert_eq!(FailureClass::of_status(status), class, "{status}");
        assert_eq!(CallFailure::class(&error), class, "{status}");
        assert_eq!(class.can_retry(false), plain, "{status}");
        assert_eq!(class.can_retry(true), idempotent, "{status}");
        assert_eq!(
            error.may_have_executed(),
            class == FailureClass::Indeterminate
        );
        assert_eq!(
            call_failure_status(&error, status) == StatusCode::SERVICE_UNAVAILABLE,
            class == FailureClass::NotExecuted
        );
    }
}

#[test]
fn internal_errors_are_indeterminate_unless_a_class_was_recorded() {
    let internal = AppErr::internal("reset");
    assert_eq!(CallFailure::class(&internal), FailureClass::Indeterminate);
    assert!(internal.may_have_executed());
    let converted = call_failure_error_of(&internal, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(CallFailure::class(&converted), FailureClass::Indeterminate);
    let settled = Business(FailureClass::Settled, false);
    let declared = AppErr::internal("reset").with_failure(&settled);
    assert_eq!(CallFailure::class(&declared), FailureClass::Settled);
    assert!(!declared.may_have_executed());
    assert_eq!(
        CallFailure::class(&AppErr::__from_derived_failure(&settled, 500)),
        FailureClass::Settled
    );
}

#[derive(Debug)]
struct Business(FailureClass, bool);

impl std::fmt::Display for Business {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("business outcome")
    }
}

impl std::error::Error for Business {}

impl CallFailure for Business {
    fn code(&self) -> &'static str {
        "business_outcome"
    }

    fn class(&self) -> FailureClass {
        self.0
    }

    fn may_have_executed(&self) -> bool {
        self.1
    }
}

#[test]
fn derived_conversion_keeps_the_declared_status_and_class() {
    let cases = [
        (Business(FailureClass::Settled, true), 422),
        (Business(FailureClass::Settled, false), 404),
        (Business(FailureClass::Indeterminate, true), 504),
        (Business(FailureClass::NotExecuted, false), 503),
    ];
    for (failure, status) in cases {
        let error = AppErr::__from_derived_failure(&failure, status);
        assert_eq!(error.status().as_u16(), status);
        assert_eq!(error.code(), Some("business_outcome"));
        assert_eq!(error.to_string(), "business outcome");
        assert_eq!(
            (
                CallFailure::class(&error),
                CallFailure::may_have_executed(&error)
            ),
            (failure.0, failure.1)
        );
    }
}

#[derive(Debug)]
enum SampleMacroError {
    Unavailable,
    Timeout,
    Invalid(String),
    Storage(String),
}

impl std::fmt::Display for SampleMacroError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => f.write_str("backend unavailable"),
            Self::Timeout => f.write_str("request timed out"),
            Self::Invalid(reason) => write!(f, "invalid: {reason}"),
            Self::Storage(detail) => write!(f, "storage failed: {detail}"),
        }
    }
}

impl std::error::Error for SampleMacroError {}

crate::impl_call_failure!(SampleMacroError {
    SampleMacroError::Unavailable => ("sample_unavailable", NotExecuted, SERVICE_UNAVAILABLE),
    SampleMacroError::Timeout => ("sample_timeout", Indeterminate, GATEWAY_TIMEOUT),
    SampleMacroError::Invalid(_) => ("sample_invalid", Settled, BAD_REQUEST),
    SampleMacroError::Storage(_) => ("sample_storage", Settled, internal),
});

#[test]
fn impl_call_failure_macro_generates_trait_and_app_err_conversion() {
    let unavailable = AppErr::from(SampleMacroError::Unavailable);
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unavailable.code(), Some("sample_unavailable"));
    assert_eq!(CallFailure::class(&unavailable), FailureClass::NotExecuted);

    let timeout = AppErr::from(SampleMacroError::Timeout);
    assert_eq!(timeout.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(timeout.code(), Some("sample_timeout"));
    assert_eq!(CallFailure::class(&timeout), FailureClass::Indeterminate);

    let invalid = AppErr::from(SampleMacroError::Invalid("bad field".to_owned()));
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    assert_eq!(invalid.code(), Some("sample_invalid"));
    assert_eq!(invalid.to_string(), "invalid: bad field");

    let storage = AppErr::from(SampleMacroError::Storage("secret host 10.0.0.1".to_owned()));
    assert_eq!(storage.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(storage.code(), Some("sample_storage"));
    assert_eq!(CallFailure::class(&storage), FailureClass::Settled);
    assert_eq!(storage.to_string(), "internal error");
}

#[test]
fn app_err_keeps_business_error_code_for_literal_owned_and_decoded_while_bounding_metric_code() {
    use crate::SideEffectFailure;

    let literal = AppErr::internal("upstream").with_code("orders_down");
    let owned = AppErr::internal("upstream").with_code(String::from("orders_down"));
    let decoded: AppErr = serde_json::from_slice(&serde_json::to_vec(&literal).unwrap()).unwrap();
    let uncoded = AppErr::internal("plain");

    assert_eq!(literal.code(), Some("orders_down"));
    assert_eq!(owned.code(), Some("orders_down"));
    assert_eq!(decoded.code(), Some("orders_down"));
    assert_eq!(uncoded.code(), None);

    // 业务错误码（报告/匹配用）在字面量、动态 String 与反序列化三者间完全一致。
    assert_eq!(CallFailure::error_code(&literal), "orders_down");
    assert_eq!(CallFailure::error_code(&owned), "orders_down");
    assert_eq!(CallFailure::error_code(&decoded), "orders_down");
    assert_eq!(CallFailure::error_code(&uncoded), "app_error");

    // 稳定指标分类保持低基数 &'static str：动态 String 与 wire 解码回落到 "app_error"。
    assert_eq!(CallFailure::code(&literal), "orders_down");
    assert_eq!(CallFailure::code(&owned), "app_error");
    assert_eq!(CallFailure::code(&decoded), "app_error");
    assert_eq!(CallFailure::code(&uncoded), "app_error");

    // 经 call_failure_error_of 与 SideEffectFailure 包装后同样保留业务错误码。
    let converted = call_failure_error_of(&owned, StatusCode::BAD_GATEWAY);
    assert_eq!(converted.code(), Some("orders_down"));
    assert_eq!(CallFailure::error_code(&converted), "orders_down");

    let side_effect: SideEffectFailure =
        serde_json::from_slice(&serde_json::to_vec(&owned).unwrap()).unwrap();
    assert_eq!(CallFailure::error_code(&side_effect), "orders_down");
    assert_eq!(CallFailure::code(&side_effect), "app_error");
}
