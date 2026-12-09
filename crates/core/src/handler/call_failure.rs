use crate::handler::AppErr;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

/// 一次失败调用对重发的含义；`CallRetry`、Task 重试、durable 订阅、HTTP 与 gRPC 映射都只按它判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    /// 确定没有执行，原样重发可能成功；HTTP 一律 503。
    NotExecuted,
    /// 可能已经执行、结果未知；只有幂等的调用才重发。
    Indeterminate,
    /// 结局已定（业务错误或永久拒绝），任何重试都得到同样的结果。
    Settled,
}

impl FailureClass {
    /// 所有重试消费方的唯一判定：`idempotent` 是调用方声明的幂等性。
    pub const fn can_retry(self, idempotent: bool) -> bool {
        match self {
            Self::NotExecuted => true,
            Self::Indeterminate => idempotent,
            Self::Settled => false,
        }
    }

    /// 没有记录分类时按状态码推出：503 是 `NotExecuted`，其余 5xx 是 `Indeterminate`，其他是 `Settled`。
    pub const fn of_status(status: StatusCode) -> Self {
        match status.as_u16() {
            503 => Self::NotExecuted,
            500..=599 => Self::Indeterminate,
            _ => Self::Settled,
        }
    }
}

/// 跨能力出站调用的失败分类，由 `Reject`、`PushError`、`DispatchError`、`EmitError`、`CryptoError`、`SignatureError`、Task 与 Resident 的错误（含 `QueueControlError`、`MaintenanceError`）和官方 plugin 的错误实现；`AppErr` 用转换时记下的分类，没有时按 [`FailureClass::of_status`]。
/// 业务错误枚举用 `#[derive(CallFailure)]` 按变体声明 code、分类与状态码。
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not implement `CallFailure`, so its failure class is unknown",
    label = "`{Self}` has no failure class",
    note = "add `#[derive(kxed::CallFailure)]` to the error enum to declare code and class per variant, or convert the error into `AppErr`"
)]
pub trait CallFailure: std::error::Error {
    /// 写进 `AppErr` 与 JSON 响应 `error` 字段的稳定机器码。
    fn code(&self) -> &'static str;

    /// 一次调用的结局；包装其他 `CallFailure` 的实现委托内层。
    fn class(&self) -> FailureClass;

    /// 副作用可能已提交。只有 `Settled` 的已执行业务错误需要覆写为 true。
    fn may_have_executed(&self) -> bool {
        self.class() == FailureClass::Indeterminate
    }
}

/// 按分类给出 HTTP 状态：`NotExecuted` 固定 503，其余用调用方给的状态。断言只校验框架映射表；
/// handler 返回的业务 `AppErr` 不经过这里，状态码由 handler 自己决定，框架原样透传。
pub fn call_failure_status(failure: &dyn CallFailure, otherwise: StatusCode) -> StatusCode {
    let not_executed = failure.class() == FailureClass::NotExecuted;
    debug_assert!(
        !(not_executed && failure.may_have_executed()),
        "{} is both not executed and possibly executed",
        failure.code()
    );
    if not_executed {
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    debug_assert_ne!(
        otherwise,
        StatusCode::SERVICE_UNAVAILABLE,
        "{} may have executed and must not map to 503",
        failure.code()
    );
    otherwise
}

/// `From<..> for AppErr` 的共用推导：状态按 [`call_failure_status`]，code 取 [`CallFailure::code`]，message 取 `Display`，分类与 `may_have_executed` 经 [`AppErr::with_failure`] 保留。
pub fn call_failure_error_of(failure: &dyn CallFailure, otherwise: StatusCode) -> AppErr {
    AppErr::new(call_failure_status(failure, otherwise), failure.to_string())
        .with_code(failure.code())
        .with_failure(failure)
}

impl AppErr {
    /// `#[derive(CallFailure)]` 生成的 `From<E> for AppErr` 的展开入口：只依赖 capability crate 的调用方写不出 `StatusCode` 的路径，宏只传数字；数字已在展开时校验为 4xx 或 5xx，且只有 `NotExecuted` 是 503。
    #[doc(hidden)]
    pub fn __from_derived_failure(failure: &dyn CallFailure, status: u16) -> Self {
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        call_failure_error_of(failure, status)
    }
}

/// 为错误枚举声明 [`CallFailure`] 与 `From<Error> for AppErr` 的轻量声明宏。
///
/// 每条映射形如 `Error::Variant { .. } => ("error_code", NotExecuted | Indeterminate | Settled, STATUS | internal)`：
/// - 第三项为 `StatusCode` 常量名（如 `BAD_REQUEST`、`SERVICE_UNAVAILABLE`）时，调用 [`call_failure_error_of`]；
/// - 第三项为 `internal` 时，构造 `AppErr::internal(&error)`（隐藏内部细节，响应体固定 `"internal error"`，原文只写日志），并保留 `code` 与 [`FailureClass`]。
#[macro_export]
macro_rules! impl_call_failure {
    (
        $ty:ty {
            $(
                $pat:pat => ($code:expr, $class:ident, $status:ident)
            ),+ $(,)?
        }
    ) => {
        impl $crate::CallFailure for $ty {
            fn code(&self) -> &'static str {
                match self {
                    $(
                        $pat => $code,
                    )+
                }
            }

            fn class(&self) -> $crate::FailureClass {
                match self {
                    $(
                        $pat => $crate::FailureClass::$class,
                    )+
                }
            }
        }

        impl ::core::convert::From<$ty> for $crate::AppErr {
            #[track_caller]
            fn from(error: $ty) -> Self {
                match &error {
                    $(
                        $pat => $crate::impl_call_failure!(@to_app_err &error, $status),
                    )+
                }
            }
        }
    };
    (@to_app_err $err:expr, internal) => {
        $crate::AppErr::internal($err)
            .with_code($crate::CallFailure::code($err))
            .with_failure($err)
    };
    (@to_app_err $err:expr, $status:ident) => {
        $crate::call_failure_error_of($err, $crate::StatusCode::$status)
    };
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
}
