use crate::handler::AppErr;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

/// 一次失败调用对重发的含义，[`CallRetry`](crate::CallRetry) 只按它决定是否重发。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    /// 确定没有执行，原样重发可能成功。
    NotExecuted,
    /// 可能已经执行、结果未知；只有幂等的调用才能重发。
    Indeterminate,
    /// 结局已定（业务错误或永久拒绝），重发得到同样的结果。
    Settled,
}

/// 跨能力出站调用的失败分类，由 `Reject`、`PushError`、`DispatchError`、`EmitDurableError`、Task、Resident
/// 与官方 plugin 的错误实现；`AppErr` 用转换时记下的分类，没有时按状态码。可重试的一律 503（响应层补 `Retry-After`），
/// 可能已执行的不得是 503。业务错误枚举用 `#[derive(CallFailure)]` 按变体声明 code 与分类。
pub trait CallFailure: std::error::Error {
    /// 写进 `AppErr` 与 JSON 响应 `error` 字段的稳定机器码。
    fn code(&self) -> &'static str;

    fn class(&self) -> FailureClass;

    /// 确定没有执行，原样重发可能成功。
    fn is_retryable(&self) -> bool {
        self.class() == FailureClass::NotExecuted
    }

    /// 无法证明没有执行，副作用可能已提交。与 [`Self::is_retryable`] 不会同时为 true；
    /// 已执行的业务错误是 `Settled` 且这里为 true，实现方覆盖默认值。
    fn may_have_executed(&self) -> bool {
        self.class() == FailureClass::Indeterminate
    }
}

/// 按分类给出 HTTP 状态：可重试的固定 503，其余用调用方给的状态。断言只校验框架映射表；
/// handler 返回的业务 `AppErr` 不经过这里，它的状态码是 handler 自己的断言，框架原样透传，
/// 提交副作用后再 `?` 到可重试错误的 handler 要自己改成非 503。
pub fn call_failure_status(failure: &dyn CallFailure, otherwise: StatusCode) -> StatusCode {
    debug_assert!(
        !(failure.is_retryable() && failure.may_have_executed()),
        "{} is both retryable and possibly executed",
        failure.code()
    );
    if failure.is_retryable() {
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    debug_assert_ne!(
        otherwise,
        StatusCode::SERVICE_UNAVAILABLE,
        "{} is not retryable and must not map to 503",
        failure.code()
    );
    otherwise
}

/// `From<..> for AppErr` 的共用推导：状态按 [`call_failure_status`]，code 取 [`CallFailure::code`]，message 取 `Display`，
/// 分类与 `may_have_executed` 经 [`AppErr::with_failure`] 保留。
pub fn app_err_of(failure: &dyn CallFailure, otherwise: StatusCode) -> AppErr {
    AppErr::new(call_failure_status(failure, otherwise), failure.to_string())
        .with_code(failure.code())
        .with_failure(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Reject;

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
                CallFailure::is_retryable(&reject),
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
}
