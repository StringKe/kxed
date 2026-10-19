use crate::app_ctx::PageCallFailure;
use crate::PageCallError;
use axum::http::StatusCode;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_livecell_fly::{ResourceError, ResourceErrorKind};

/// Resource service 里 `LivecellAppCtx::call(..).await?` 的转换：页面按 [`into_resource_error`] 的种类显示 Fly 内置文案，`LivecellPlugin` 未启动时是 `Failed`。
impl From<PageCallError> for ResourceError {
    fn from(error: PageCallError) -> Self {
        match error.0 {
            PageCallFailure::NotStarted(error) => error.into(),
            PageCallFailure::Failed(error) => into_resource_error(error),
        }
    }
}

/// 页面动作调用 kxed 能力失败时的 Resource 失败，按 [`CallFailure::class`]（与 Task、durable 订阅同一判定）：`NotExecuted` 是 `Failed`，
/// `Indeterminate` 是 `Unconfirmed`（可能已生效，重提前先核对），`Settled` 按状态码归到 NotFound、Denied、Conflict、Invalid，
/// 5xx 在 `may_have_executed` 时归 `Unconfirmed`、否则归 `Failed`。文案用 Fly 内置的通用文案、按 page locale 显示，不带错误原文。
pub fn into_resource_error(error: impl Into<AppErr>) -> ResourceError {
    let error = error.into();
    ResourceError::operation(kind_of(&error))
}

fn kind_of(error: &AppErr) -> ResourceErrorKind {
    match error.class() {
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
    use crate::LivecellAppCtx;
    use kxed_core::{call_failure_error_of, Reject};
    use kxed_livecell::Language;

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

    async fn run_action(handle: &LivecellAppCtx, failure: Reject) -> Result<u8, ResourceError> {
        handle
            .call(|_| async move { Err::<u8, _>(failure) })
            .await?;
        Ok(0)
    }

    #[tokio::test]
    async fn resource_services_turn_kxed_call_failures_into_resource_errors_with_question_mark() {
        let idle = LivecellAppCtx::default();
        let error = run_action(&idle, Reject::NoRoute).await.unwrap_err();
        assert_eq!(error.kind(), ResourceErrorKind::Failed);

        let plugin = crate::LivecellPlugin::new();
        let handle = plugin.app_ctx();
        let mut running = kxed_core::testing::PluginHarness::new()
            .plugin(plugin)
            .boot()
            .await
            .unwrap();
        let missing = run_action(&handle, Reject::NoRoute).await.unwrap_err();
        assert_eq!(missing.kind(), ResourceErrorKind::NotFound);
        let zh = Language::parse("zh-CN").unwrap();
        let failed = run_action(&handle, Reject::Busy).await.unwrap_err();
        assert_eq!(failed.kind(), ResourceErrorKind::Failed);
        assert_eq!(
            failed.localized_message(&zh),
            into_resource_error(Reject::Busy).localized_message(&zh)
        );
        running.shutdown().await.unwrap();
    }

    #[test]
    fn the_failure_class_decides_between_retry_and_check_first() {
        let commit_unknown = call_failure_error_of(
            &Outcome(FailureClass::Indeterminate, true),
            StatusCode::INTERNAL_SERVER_ERROR,
        );
        let unknown = into_resource_error(commit_unknown);
        assert_eq!(unknown.kind(), ResourceErrorKind::Unconfirmed);
        assert!(!unknown.message().contains("10.0.0.7"), "{unknown}");
        let zh = Language::parse("zh-CN").unwrap();
        assert_eq!(
            unknown.localized_message(&zh),
            "操作可能已经生效，请先核对结果再决定是否重试"
        );

        let busy = into_resource_error(Reject::Busy);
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
            let error = call_failure_error_of(&outcome, StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(into_resource_error(error).kind(), kind, "{outcome:?}");
        }
        assert_eq!(
            into_resource_error(AppErr::internal("connection reset")).kind(),
            ResourceErrorKind::Unconfirmed
        );
        let rewrapped = call_failure_error_of(
            &AppErr::internal("connection reset"),
            StatusCode::INTERNAL_SERVER_ERROR,
        );
        assert_eq!(
            into_resource_error(rewrapped).kind(),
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
            let error = call_failure_error_of(&Outcome(FailureClass::Settled, false), status);
            assert_eq!(into_resource_error(error).kind(), kind, "{status}");
        }
        assert_eq!(
            into_resource_error(Reject::NoRoute).kind(),
            ResourceErrorKind::NotFound
        );
        let gateway = AppErr::new(StatusCode::GATEWAY_TIMEOUT, "upstream");
        assert_eq!(
            into_resource_error(gateway).kind(),
            ResourceErrorKind::Unconfirmed
        );
    }
}
