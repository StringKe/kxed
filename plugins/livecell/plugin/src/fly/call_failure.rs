use axum::http::StatusCode;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_livecell_fly::{ResourceError, ResourceErrorKind};

/// 页面动作调用 kxed 能力失败时的 Resource 失败，按 [`CallFailure::retry_class`]（与 Task、durable 订阅同一判定）：`NotExecuted` 是 `Failed`，
/// `Indeterminate` 是 `Unconfirmed`（可能已生效，重提前先核对），`Settled` 按状态码归到 NotFound、Denied、Conflict、Invalid，
/// 5xx 在 `may_have_executed` 时归 `Unconfirmed`、否则归 `Failed`。文案用 Fly 内置的通用文案、按 page locale 显示，不带错误原文。
pub fn resource_error_of(error: impl Into<AppErr>) -> ResourceError {
    let error = error.into();
    ResourceError::operation(kind_of(&error))
}

fn kind_of(error: &AppErr) -> ResourceErrorKind {
    match error.retry_class() {
        FailureClass::NotExecuted => ResourceErrorKind::Failed,
        FailureClass::Indeterminate => ResourceErrorKind::Unconfirmed,
        FailureClass::Settled => match error.status() {
            StatusCode::NOT_FOUND | StatusCode::GONE => ResourceErrorKind::NotFound,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ResourceErrorKind::Denied,
            StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => ResourceErrorKind::Conflict,
            status if status.is_client_error() => ResourceErrorKind::Invalid,
            _ if error.may_have_executed() => ResourceErrorKind::Unconfirmed,
            _ => ResourceErrorKind::Failed,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::{app_err_of, Reject};
    use kxed_livecell::Locale;

    #[derive(Debug)]
    struct Outcome(FailureClass, bool);

    impl std::fmt::Display for Outcome {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("storage at 10.0.0.7 timed out")
        }
    }

    impl std::error::Error for Outcome {}

    impl CallFailure for Outcome {
        fn code(&self) -> &'static str {
            "outcome"
        }

        fn class(&self) -> FailureClass {
            self.0
        }

        fn may_have_executed(&self) -> bool {
            self.1
        }
    }

    #[test]
    fn the_failure_class_decides_between_retry_and_check_first() {
        let commit_unknown = app_err_of(
            &Outcome(FailureClass::Indeterminate, true),
            StatusCode::INTERNAL_SERVER_ERROR,
        );
        let unknown = resource_error_of(commit_unknown);
        assert_eq!(unknown.kind(), ResourceErrorKind::Unconfirmed);
        assert!(!unknown.message().contains("10.0.0.7"), "{unknown}");
        let zh = Locale::parse("zh-CN").unwrap();
        assert_eq!(
            unknown.localized_message(&zh),
            "操作可能已经生效，请先核对结果再重试。"
        );

        let busy = resource_error_of(Reject::Busy);
        assert_eq!(busy.kind(), ResourceErrorKind::Failed);
    }

    #[test]
    fn server_errors_that_may_have_executed_ask_to_check_first() {
        let cases = [
            (
                Outcome(FailureClass::Settled, true),
                ResourceErrorKind::Unconfirmed,
            ),
            (
                Outcome(FailureClass::Settled, false),
                ResourceErrorKind::Failed,
            ),
        ];
        for (outcome, kind) in cases {
            let error = app_err_of(&outcome, StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(resource_error_of(error).kind(), kind, "{outcome:?}");
        }
        assert_eq!(
            resource_error_of(AppErr::internal("connection reset")).kind(),
            ResourceErrorKind::Unconfirmed
        );
        let rewrapped = app_err_of(
            &AppErr::internal("connection reset"),
            StatusCode::INTERNAL_SERVER_ERROR,
        );
        assert_eq!(
            resource_error_of(rewrapped).kind(),
            ResourceErrorKind::Unconfirmed
        );
    }

    #[test]
    fn settled_failures_follow_their_status() {
        let cases = [
            (StatusCode::NOT_FOUND, ResourceErrorKind::NotFound),
            (StatusCode::FORBIDDEN, ResourceErrorKind::Denied),
            (StatusCode::UNAUTHORIZED, ResourceErrorKind::Denied),
            (StatusCode::CONFLICT, ResourceErrorKind::Conflict),
            (StatusCode::UNPROCESSABLE_ENTITY, ResourceErrorKind::Invalid),
            (StatusCode::PAYLOAD_TOO_LARGE, ResourceErrorKind::Invalid),
        ];
        for (status, kind) in cases {
            let error = app_err_of(&Outcome(FailureClass::Settled, false), status);
            assert_eq!(resource_error_of(error).kind(), kind, "{status}");
        }
        assert_eq!(
            resource_error_of(Reject::NoRoute).kind(),
            ResourceErrorKind::NotFound
        );
        let gateway = AppErr::new(StatusCode::GATEWAY_TIMEOUT, "upstream");
        assert_eq!(
            resource_error_of(gateway).kind(),
            ResourceErrorKind::Unconfirmed
        );
    }
}
