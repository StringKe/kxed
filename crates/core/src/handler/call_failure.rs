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
/// 可能已执行的不得是 503。业务错误枚举用 `#[derive(CallFailure)]` 按变体声明 code、分类与状态码。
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

/// 持久重试（durable Event 订阅与 Task 业务错误）与 Fly `resource_error_of` 共用的分类：没有记录分类的 `AppErr` 5xx（`AppErr::internal`、io 错误）
/// 多是瞬时故障，按 `Indeterminate` 重试而不当作结局已定。
#[doc(hidden)]
pub fn retry_class(failure: &(dyn CallFailure + 'static)) -> FailureClass {
    let unclassified_server_error = (failure as &(dyn std::error::Error + 'static))
        .downcast_ref::<AppErr>()
        .is_some_and(|app| app.recorded_class().is_none() && app.status().is_server_error());
    match failure.class() {
        FailureClass::Settled if unclassified_server_error => FailureClass::Indeterminate,
        class => class,
    }
}

impl AppErr {
    /// `#[derive(CallFailure)]` 生成的 `From<E> for AppErr` 的展开入口：facade 根路径没有 `StatusCode`，
    /// 宏只能传数字；数字已在展开时校验为 4xx 或 5xx，且只有 `NotExecuted` 是 503。
    #[doc(hidden)]
    pub fn __from_derived_failure(failure: &dyn CallFailure, status: u16) -> Self {
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        app_err_of(failure, status)
    }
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

    #[test]
    fn retry_class_treats_unclassified_server_errors_as_indeterminate() {
        let class = |error: &AppErr| retry_class(error);
        assert_eq!(
            class(&AppErr::internal("reset")),
            FailureClass::Indeterminate
        );
        assert_eq!(
            class(&AppErr::new(StatusCode::CONFLICT, "taken")),
            FailureClass::Settled
        );
        assert_eq!(
            class(&AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy")),
            FailureClass::NotExecuted
        );
        let settled = Business(FailureClass::Settled, true);
        assert_eq!(retry_class(&settled), FailureClass::Settled);
        assert_eq!(
            class(&AppErr::__from_derived_failure(&settled, 500)),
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
}
