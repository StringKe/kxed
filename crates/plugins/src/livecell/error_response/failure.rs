//! `RuntimeError` 到 `AppErr` 的公开映射。
//! 两个类型分属 engine 与 kxed-core，孤儿规则不允许写成 `From`；handler、Task 与命令经 `ctx.livecell()?` 直接拿到 `AppErr`，直接调 `LivecellRuntime` 时写 `.map_err(runtime_error_of)?`。

use super::{runtime_app_error, runtime_live_error, runtime_retryable};
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_livecell::{LiveErrorKind, RuntimeError};
use std::time::Duration;

/// 状态码与浏览器拿到的 Livecell 响应相同，组件错误带它的 `component_*` code，文案同样脱敏。
/// 分类：`OutcomeUnknown`、`Interrupted`、`UploadRaced` 与组件的 `Unconfirmed` 是 `Indeterminate`（409），503 是 `NotExecuted` 并带 `Retry-After`，`SessionNotFound`（404）与 `UploadUnavailable`（500）是 `Settled`，其余按状态码推出。
pub fn runtime_error_of(error: RuntimeError) -> AppErr {
    let class = runtime_class(&error);
    let retry = runtime_retryable(&error);
    let code = runtime_code(&error);
    let mut converted = runtime_app_error(error).with_failure(&Classified(class));
    if let Some(code) = code {
        converted = converted.with_code(code);
    }
    if retry {
        converted = converted.with_retry_after(Duration::from_secs(1));
    }
    converted
}

/// 组件错误取组件的 code；404 的 page_gone 同时代表 page 已回收，浏览器凭它停止重试并提示刷新。
pub(crate) fn runtime_code(error: &RuntimeError) -> Option<String> {
    runtime_live_error(error)
        .map(|live| live.code().to_owned())
        .or_else(|| routing_code(error).map(str::to_owned))
}

/// 跨进程转交（通知动作与 mesh 转发）的结局：JSON 客户端按 code 区分结果未知、可重试与会话失效，不靠状态码猜。
fn routing_code(error: &RuntimeError) -> Option<&'static str> {
    match error {
        RuntimeError::OutcomeUnknown => Some("livecell_outcome_unknown"),
        RuntimeError::Interrupted => Some("livecell_interrupted"),
        RuntimeError::Addressing => Some("livecell_unavailable"),
        RuntimeError::SessionNotFound => Some("livecell_session_not_found"),
        RuntimeError::PageNotFound => Some(super::PAGE_GONE_CODE),
        // 与同为 409 的 UploadRaced、结果未知分开：只有它确知没有写入，浏览器上传据此换新 revision 重传。
        RuntimeError::Revision { .. } => Some(super::REVISION_CONFLICT_CODE),
        _ => None,
    }
}

fn runtime_class(error: &RuntimeError) -> FailureClass {
    let unconfirmed =
        runtime_live_error(error).is_some_and(|live| live.kind() == LiveErrorKind::Unconfirmed);
    match error {
        RuntimeError::OutcomeUnknown | RuntimeError::Interrupted | RuntimeError::UploadRaced => {
            FailureClass::Indeterminate
        }
        _ if unconfirmed => FailureClass::Indeterminate,
        // 没装上传 handler 时请求在 handler 之前就被拒，500 按状态码会推成可能已执行。
        RuntimeError::UploadUnavailable => FailureClass::Settled,
        other => FailureClass::of_status(super::runtime_status(other)),
    }
}

/// `AppErr::with_failure` 只读分类：409 的结果未知按状态码推不出来，要显式记下。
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
        UNCODED
    }

    fn class(&self) -> FailureClass {
        self.0
    }
}

const UNCODED: &str = "app_error";

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::http::StatusCode;
    use kxed_livecell::LiveError;

    fn app(error: RuntimeError) -> Result<(), AppErr> {
        let call: Result<(), RuntimeError> = Err(error);
        call.map_err(runtime_error_of)?;
        Ok(())
    }

    #[test]
    fn runtime_errors_keep_the_livecell_status_and_their_failure_class() {
        let cases = [
            (
                RuntimeError::OutcomeUnknown,
                StatusCode::CONFLICT,
                FailureClass::Indeterminate,
                false,
            ),
            (
                RuntimeError::Interrupted,
                StatusCode::CONFLICT,
                FailureClass::Indeterminate,
                false,
            ),
            (
                RuntimeError::Addressing,
                StatusCode::SERVICE_UNAVAILABLE,
                FailureClass::NotExecuted,
                true,
            ),
            (
                RuntimeError::Busy { resource: "queue" },
                StatusCode::SERVICE_UNAVAILABLE,
                FailureClass::NotExecuted,
                true,
            ),
            (
                RuntimeError::InvalidNotification,
                StatusCode::BAD_REQUEST,
                FailureClass::Settled,
                false,
            ),
            (
                RuntimeError::SessionNotFound,
                StatusCode::NOT_FOUND,
                FailureClass::Settled,
                false,
            ),
            (
                RuntimeError::UploadUnavailable,
                StatusCode::INTERNAL_SERVER_ERROR,
                FailureClass::Settled,
                false,
            ),
            (
                RuntimeError::Serialization("encoder".into()),
                StatusCode::INTERNAL_SERVER_ERROR,
                FailureClass::Indeterminate,
                false,
            ),
        ];
        for (runtime, status, class, retry) in cases {
            let error = app(runtime).unwrap_err();
            assert_eq!(error.status(), status, "{error}");
            assert_eq!(CallFailure::class(&error), class, "{error}");
            assert_eq!(error.retry_after().is_some(), retry, "{error}");
        }
    }

    #[test]
    fn cross_process_outcomes_carry_a_code() {
        let cases = [
            (RuntimeError::OutcomeUnknown, "livecell_outcome_unknown"),
            (RuntimeError::Interrupted, "livecell_interrupted"),
            (RuntimeError::Addressing, "livecell_unavailable"),
            (RuntimeError::SessionNotFound, "livecell_session_not_found"),
        ];
        for (runtime, code) in cases {
            assert_eq!(app(runtime).unwrap_err().code(), Some(code));
        }
    }

    #[test]
    fn component_errors_carry_their_code_and_keep_private_detail_out() {
        let unconfirmed = app(RuntimeError::Component(LiveError::unconfirmed(
            "check first",
        )))
        .unwrap_err();
        assert_eq!(unconfirmed.code(), Some("component_unconfirmed"));
        assert_eq!(
            CallFailure::class(&unconfirmed),
            FailureClass::Indeterminate
        );
        let internal = app(RuntimeError::Component(LiveError::internal(
            "postgres://u:hunter2@db",
        )))
        .unwrap_err();
        assert_eq!(internal.code(), Some("component_internal"));
        assert!(!internal.to_string().contains("hunter2"), "{internal}");
    }
}
