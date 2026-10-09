use super::status;
use crate::{AppErr, CallFailure};
use axum::http::StatusCode;
use kxed_core::FailureClass;
use std::time::Duration;
use tonic::Code;

fn ascii(status: &tonic::Status, key: &str) -> Option<String> {
    status
        .metadata()
        .get(key)
        .map(|value| value.to_str().unwrap().to_owned())
}

#[derive(Debug)]
struct Classified(FailureClass);

impl std::fmt::Display for Classified {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:?}", self.0)
    }
}

impl std::error::Error for Classified {}

impl CallFailure for Classified {
    fn code(&self) -> &'static str {
        "classified"
    }

    fn class(&self) -> FailureClass {
        self.0
    }
}

#[test]
fn settled_errors_map_by_http_status() {
    let cases = [
        (AppErr::bad_request("bad"), Code::InvalidArgument),
        (AppErr::unprocessable("rejected"), Code::InvalidArgument),
        (AppErr::unauthorized(), Code::Unauthenticated),
        (AppErr::forbidden(), Code::PermissionDenied),
        (AppErr::not_found("missing"), Code::NotFound),
        (AppErr::conflict("paid"), Code::Aborted),
        (
            AppErr::new(StatusCode::PAYLOAD_TOO_LARGE, "big"),
            Code::ResourceExhausted,
        ),
        (
            AppErr::new(StatusCode::TOO_MANY_REQUESTS, "slow down"),
            Code::ResourceExhausted,
        ),
        (
            AppErr::new(StatusCode::GONE, "gone"),
            Code::FailedPrecondition,
        ),
        (
            AppErr::new(StatusCode::NOT_IMPLEMENTED, "later")
                .with_failure(&Classified(FailureClass::Settled)),
            Code::Unimplemented,
        ),
        (
            AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "corrupt")
                .with_failure(&Classified(FailureClass::Settled)),
            Code::Internal,
        ),
    ];
    for (error, expected) in cases {
        let message = error.to_string();
        let status = status(error);
        assert_eq!(status.code(), expected, "{status:?}");
        assert_eq!(status.message(), message);
    }
}

/// 可重发与结果未知的错误不能都落成 INTERNAL，客户端靠 gRPC code 决定重发还是先查询。
#[test]
fn retry_semantics_decide_unavailable_and_unknown() {
    let unavailable = status(AppErr::authentication_unavailable());
    assert_eq!(unavailable.code(), Code::Unavailable);
    assert_eq!(ascii(&unavailable, "retry-after").as_deref(), Some("1"));
    assert_eq!(
        ascii(&unavailable, "kxed-error").as_deref(),
        Some("authentication_unavailable")
    );

    let unknown = AppErr::new(
        StatusCode::GATEWAY_TIMEOUT,
        "task commit outcome is unknown",
    )
    .with_code("commit_unknown")
    .with_detail("task_id", "t-42");
    let unknown = status(unknown);
    assert_eq!(unknown.code(), Code::Unknown);
    assert_eq!(ascii(&unknown, "kxed-task-id").as_deref(), Some("t-42"));
    assert_eq!(ascii(&unknown, "retry-after"), None);

    let recorded = AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
        .with_failure(&Classified(FailureClass::Indeterminate));
    assert_eq!(status(recorded).code(), Code::Unknown);
    assert_eq!(status(AppErr::internal("db down")).code(), Code::Unknown);
    let recorded = AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy")
        .with_failure(&Classified(FailureClass::NotExecuted));
    assert_eq!(status(recorded).code(), Code::Unavailable);
}

#[test]
fn explicit_retry_after_details_and_fields_reach_the_metadata() {
    let error = AppErr::new(StatusCode::TOO_MANY_REQUESTS, "slow down")
        .with_code("rate_limited")
        .with_retry_after(Duration::from_millis(2500))
        .with_detail("quota", "export")
        .with_detail("owner", "Zoë")
        .with_field_error("email", "is taken")
        .with_field_error("email", "is too long");
    let status = status(error);
    assert_eq!(ascii(&status, "retry-after").as_deref(), Some("3"));
    assert_eq!(ascii(&status, "kxed-quota").as_deref(), Some("export"));
    assert_eq!(ascii(&status, "kxed-owner"), None);
    let owner = status.metadata().get_bin("kxed-owner-bin").unwrap();
    assert_eq!(owner.to_bytes().unwrap().as_ref(), "Zoë".as_bytes());
    let fields: serde_json::Value =
        serde_json::from_str(&ascii(&status, "kxed-fields").unwrap()).unwrap();
    assert_eq!(
        fields,
        serde_json::json!({"email": ["is taken", "is too long"]})
    );
}

/// 能力错误不必先转 `AppErr`：`status` 收 `impl Into<AppErr>`，`map_err(kxed::grpc::status)` 直接可用。
/// 没有分类的 io 错误结果未知，客户端看到 `Unknown`，先查询再决定是否重发。
#[test]
fn capability_errors_convert_through_their_app_err() {
    let failed: Result<(), std::io::Error> = Err(std::io::Error::other("/var/db"));
    let status = failed.map_err(status).unwrap_err();
    assert_eq!(status.code(), Code::Unknown);
    assert_eq!(status.message(), "internal error");
}
