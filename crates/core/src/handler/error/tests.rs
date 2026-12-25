use super::AppErr;
use crate::Reject;
use crate::http::StatusCode;
use crate::http::header::RETRY_AFTER;
use crate::http::response::IntoResponse;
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
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
    assert!(unconfirmed.may_have_executed() && !unconfirmed.class().can_retry(false));
    let conflict = AppErr::new(StatusCode::CONFLICT, "order is already paid");
    assert_eq!(conflict.class(), FailureClass::Settled);
    assert_eq!(CallFailure::code(&conflict), "app_error");
    let wire = serde_json::json!([409, "x", "order_paid", null, [], [], [], null]);
    let decoded: AppErr = serde_json::from_value(wire).unwrap();
    assert_eq!(decoded.code(), Some("order_paid"));
    assert_eq!(CallFailure::code(&decoded), "app_error");
}

/// 执行侧 panic 这类 500 来源是 `Indeterminate`：转成 `AppErr` 后仍要可重发（幂等时）且报告可能已执行。
#[derive(Debug)]
struct Outcome(crate::FailureClass, bool);

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl std::error::Error for Outcome {}

impl crate::CallFailure for Outcome {
    fn code(&self) -> &'static str {
        "outcome"
    }

    fn class(&self) -> crate::FailureClass {
        self.0
    }

    fn may_have_executed(&self) -> bool {
        self.1
    }
}

#[test]
fn converted_failures_keep_their_class_and_execution_on_a_500() {
    use crate::{CallFailure, FailureClass, call_failure_error_of};
    let cases = [
        (
            Outcome(FailureClass::Indeterminate, true),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            Outcome(FailureClass::Settled, true),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            Outcome(FailureClass::Settled, false),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            Outcome(FailureClass::NotExecuted, false),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    ];
    for (failure, otherwise) in cases {
        let error = call_failure_error_of(&failure, otherwise);
        assert_eq!(error.class(), failure.0, "{failure:?}");
        assert_eq!(error.may_have_executed(), failure.1, "{failure:?}");
        let encoded = serde_json::to_vec(&error).unwrap();
        let decoded: AppErr = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, error, "{failure:?}");
        assert_eq!(decoded.class(), failure.0, "{failure:?}");
        assert_eq!(decoded.may_have_executed(), failure.1, "{failure:?}");
    }
    let plain = AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "x");
    assert_eq!(plain.class(), FailureClass::Indeterminate);
    assert!(plain.may_have_executed());
    let rejected = AppErr::new(StatusCode::CONFLICT, "x");
    assert!(!rejected.may_have_executed());
    let wiring = AppErr::wiring("plugin missing").with_code("state_not_registered");
    assert_eq!(wiring.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(wiring.to_string(), "internal error");
    assert_eq!(wiring.class(), FailureClass::Settled);
    assert!(!wiring.may_have_executed() && !wiring.class().can_retry(true));
    let decoded: AppErr = serde_json::from_slice(&serde_json::to_vec(&wiring).unwrap()).unwrap();
    assert_eq!(decoded.class(), FailureClass::Settled);
    let invariant = AppErr::invariant("tenant column is empty");
    assert_eq!(invariant.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(invariant.to_string(), "internal error");
    assert_eq!(invariant.class(), FailureClass::Settled);
    assert!(invariant.may_have_executed() && !invariant.class().can_retry(true));
    let decoded: AppErr = serde_json::from_slice(&serde_json::to_vec(&invariant).unwrap()).unwrap();
    assert_eq!(
        (decoded.class(), decoded.may_have_executed()),
        (FailureClass::Settled, true)
    );
}

#[test]
fn a_failure_that_contradicts_the_status_is_rejected_on_decode() {
    for wire in [
        serde_json::json!([500, "x", null, null, [], [], [], ["not_executed", false]]),
        serde_json::json!([503, "x", null, null, [], [], [], ["settled", true]]),
        serde_json::json!([503, "x", null, null, [], [], [], ["not_executed", true]]),
    ] {
        assert!(
            serde_json::from_value::<AppErr>(wire.clone()).is_err(),
            "{wire}"
        );
    }
    let accepted = serde_json::json!([503, "x", null, null, [], [], [], ["not_executed", false]]);
    assert!(serde_json::from_value::<AppErr>(accepted).is_ok());
}

#[tokio::test(start_paused = true)]
async fn an_indeterminate_500_is_resent_only_when_the_call_is_idempotent() {
    use crate::{CallRetry, FailureClass, call_failure_error_of};
    use std::cell::Cell;
    let run = |idempotent: bool| async move {
        let calls = Cell::new(0);
        let retry = CallRetry::new(3);
        let retry = if idempotent {
            retry.idempotent()
        } else {
            retry
        };
        let outcome = retry
            .run(|| {
                calls.set(calls.get() + 1);
                let first = calls.get() == 1;
                let panicked = Outcome(FailureClass::Indeterminate, true);
                let error = call_failure_error_of(&panicked, StatusCode::INTERNAL_SERVER_ERROR);
                std::future::ready(if first { Err(error) } else { Ok(()) })
            })
            .await;
        (outcome.is_ok(), calls.get())
    };
    assert_eq!(run(false).await, (false, 1));
    assert_eq!(run(true).await, (true, 2));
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
    use crate::http::header::WWW_AUTHENTICATE;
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

/// 配置不在运行期重载，重试读到同一份：`?` 转来的配置错误与接线错误同为未执行的 `Settled`，过 wire 也不变。
#[test]
fn configuration_errors_are_settled_and_not_executed() {
    use crate::{CallFailure, FailureClass};
    let class = |error: &AppErr| (error.class(), error.may_have_executed());
    let config = AppErr::from(crate::ConfigError::Unavailable);
    assert_eq!(class(&config), (FailureClass::Settled, false));
    assert!(!config.class().can_retry(true));
    let decoded: AppErr = serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
    assert_eq!(class(&decoded), (FailureClass::Settled, false));
}

/// 原文留给命令进程，不进响应体与 wire；相等比较不看它，配置错误另带退出类别。
#[test]
fn hidden_causes_stay_readable_for_the_command_process_only() {
    let io = AppErr::from(std::io::Error::new(ErrorKind::NotFound, "no such file"));
    assert_eq!(io.internal_cause(), Some("no such file"));
    assert_eq!(io.command_exit(), None);
    let config = AppErr::from(crate::ConfigError::Unavailable);
    assert!(config.internal_cause().is_some());
    assert_eq!(config.command_exit(), Some(super::CommandExit::Config));
    let internal = AppErr::internal("db down at 10.0.0.7");
    assert_eq!(internal.internal_cause(), Some("db down at 10.0.0.7"));
    assert_eq!(internal, AppErr::internal("another cause"));
    assert_eq!(
        AppErr::new(StatusCode::CONFLICT, "paid").internal_cause(),
        None
    );

    let wire = serde_json::to_string(&internal).unwrap();
    assert!(!wire.contains("10.0.0.7"), "{wire}");
    let decoded: AppErr = serde_json::from_str(&wire).unwrap();
    assert_eq!(decoded.internal_cause(), None);
}

#[tokio::test]
async fn error_response_body_includes_request_id_only_inside_request_scope() {
    let err = AppErr::new(StatusCode::BAD_REQUEST, "invalid input").with_code("bad_input");
    let outside = super::error_body(&err);
    assert!(outside.get("request_id").is_none());

    let req = crate::RequestContext::new("req-err-77", crate::plugin::AppState::default());
    let inside = crate::audit::within_request(req, async {
        let resp = err.into_response();
        let bytes = crate::http::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
    })
    .await;
    assert_eq!(inside["request_id"], "req-err-77");
    assert_eq!(inside["error"], "bad_input");
}
