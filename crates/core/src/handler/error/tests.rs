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

/// 限频按调用位置分组：同一函数里两处 `?` 各自记一条，不会互相压制。
#[test]
fn each_conversion_site_logs_its_own_internal_error() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct Count(Arc<AtomicUsize>);

    impl tracing::Subscriber for Count {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() == tracing::Level::ERROR
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, _: &tracing::Event<'_>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    fn two_sites(first: Result<(), String>, second: Result<(), String>) -> Result<(), AppErr> {
        first?;
        second?;
        Ok(())
    }

    let count = Arc::new(AtomicUsize::new(0));
    tracing::subscriber::with_default(Count(count.clone()), || {
        crate::testing::pin_callsite_interest();
        let first = two_sites(Err("first site".into()), Ok(()));
        let second = two_sites(Ok(()), Err("second site".into()));
        assert_eq!(first.unwrap_err().to_string(), "internal error");
        assert_eq!(second.unwrap_err().to_string(), "internal error");
    });
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[test]
fn an_explicit_internal_status_keeps_its_public_message() {
    let error = AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "search failed");
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.to_string(), "search failed");
}

#[test]
fn app_errors_classify_by_their_status() {
    use crate::{CallFailure, FailureClass, PushError};
    let busy = AppErr::from(Reject::Busy);
    assert_eq!(busy.class(), FailureClass::NotExecuted);
    assert_eq!(CallFailure::code(&busy), "busy");
    let unconfirmed = AppErr::from(PushError::Unconfirmed);
    assert_eq!(unconfirmed.class(), FailureClass::Indeterminate);
    assert!(unconfirmed.may_have_executed() && !unconfirmed.is_retryable());
    let conflict = AppErr::new(StatusCode::CONFLICT, "order is already paid");
    assert_eq!(conflict.class(), FailureClass::Settled);
    assert_eq!(CallFailure::code(&conflict), "app_error");
    let wire = serde_json::json!([409, "x", "order_paid", null, [], []]);
    let decoded: AppErr = serde_json::from_value(wire).unwrap();
    assert_eq!(decoded.code(), Some("order_paid"));
    assert_eq!(CallFailure::code(&decoded), "app_error");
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
fn every_401_carries_the_bearer_challenge_and_framework_rejections_carry_codes() {
    use axum::http::header::WWW_AUTHENTICATE;
    let business = AppErr::new(StatusCode::UNAUTHORIZED, "sign in first").into_response();
    assert_eq!(
        business.headers()[WWW_AUTHENTICATE],
        "Bearer realm=\"kxed\""
    );
    let cases = [
        (
            AppErr::unauthorized(),
            StatusCode::UNAUTHORIZED,
            "unauthorized",
        ),
        (AppErr::forbidden(), StatusCode::FORBIDDEN, "forbidden"),
        (
            AppErr::authentication_unavailable(),
            StatusCode::SERVICE_UNAVAILABLE,
            "authentication_unavailable",
        ),
        (
            AppErr::authorization_unavailable(),
            StatusCode::SERVICE_UNAVAILABLE,
            "authorization_unavailable",
        ),
    ];
    for (error, status, code) in cases {
        assert_eq!(error.code(), Some(code));
        let response = error.into_response();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["content-type"], "application/json");
        assert_eq!(
            response.headers().contains_key(WWW_AUTHENTICATE),
            status == StatusCode::UNAUTHORIZED
        );
    }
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
