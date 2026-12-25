use kxed_core::http::StatusCode;
use kxed_core::http::body::to_bytes;
use kxed_core::http::header::CONTENT_TYPE;
use kxed_core::http::response::IntoResponse;
use kxed_core::{AppErr, CallFailure, FailureClass, Reject};

const CASES: [(Reject, StatusCode, &str, bool, &str); 6] = [
    (
        Reject::Busy,
        StatusCode::SERVICE_UNAVAILABLE,
        "busy",
        true,
        "delivery capacity is exhausted",
    ),
    (
        Reject::Closed,
        StatusCode::SERVICE_UNAVAILABLE,
        "closed",
        true,
        "delivery path is closed",
    ),
    (
        Reject::PeerDead,
        StatusCode::SERVICE_UNAVAILABLE,
        "peer_dead",
        true,
        "target process is unavailable",
    ),
    (
        Reject::NoRoute,
        StatusCode::NOT_FOUND,
        "no_route",
        false,
        "no delivery route to the target",
    ),
    (
        Reject::TooLarge,
        StatusCode::PAYLOAD_TOO_LARGE,
        "too_large",
        false,
        "payload exceeds the delivery size limit",
    ),
    (
        Reject::Encode,
        StatusCode::INTERNAL_SERVER_ERROR,
        "encode_failed",
        false,
        "payload could not be encoded",
    ),
];

#[test]
fn every_reject_has_one_status_code_failure_class_and_message() {
    for (reject, status, code, retryable, message) in CASES {
        assert_eq!(AppErr::from(reject).status(), status, "{reject:?}");
        assert_eq!(AppErr::from(reject).code(), Some(code), "{reject:?}");
        assert_eq!(reject.code(), code);
        let not_executed = CallFailure::class(&reject) == FailureClass::NotExecuted;
        assert_eq!(not_executed, retryable, "{reject:?}");
        assert_eq!(not_executed, status == StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(reject.to_string(), message);
        assert_eq!(AppErr::from(reject).to_string(), message);
    }
}

fn propagate(reject: Reject) -> Result<(), Box<dyn std::error::Error>> {
    let sent: Result<(), Reject> = Err(reject);
    sent?;
    Ok(())
}

#[test]
fn a_reject_propagates_through_box_dyn_error_and_downcasts_back() {
    let error = propagate(Reject::Busy).expect_err("rejected");
    assert_eq!(error.downcast_ref::<Reject>(), Some(&Reject::Busy));
}

/// 响应体给客户端稳定的 code 与可读 message，不泄露 Rust 变体名。
#[tokio::test]
async fn the_response_body_is_json_with_the_code_and_no_variant_name() {
    for (reject, status, code, _, message) in CASES {
        let response = AppErr::from(reject).into_response();
        assert_eq!(response.status(), status, "{reject:?}");
        assert_eq!(response.headers()[CONTENT_TYPE], "application/json");
        let body = to_bytes(response.into_body(), 1024).await.expect("body");
        let value: serde_json::Value = serde_json::from_slice(&body).expect("json body");
        assert_eq!(value["error"], code);
        assert_eq!(value["message"], message);
        assert!(
            !String::from_utf8_lossy(&body).contains(&format!("{reject:?}")),
            "{reject:?}"
        );
    }
}
