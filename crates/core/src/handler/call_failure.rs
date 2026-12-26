use crate::handler::AppErr;
use crate::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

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
    /// 写进指标标签的低基数稳定分类码；固定 `'static`，避免动态业务码或远端解码值撑爆指标维度。
    fn code(&self) -> &'static str;

    /// 面向错误报告、过滤匹配与响应透传的业务错误码，可借用动态 `String` 或 wire 解码值。
    /// 默认复用 [`Self::code`]；持有动态错误码的类型（如 [`AppErr`]）覆写返回真实业务码。
    fn error_code(&self) -> &str {
        self.code()
    }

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

/// `From<..> for AppErr` 的共用推导：状态按 [`call_failure_status`]，code 保留 [`CallFailure::error_code`]，message 取 `Display`，分类与 `may_have_executed` 经 [`AppErr::with_failure`] 保留。
pub fn call_failure_error_of(failure: &dyn CallFailure, otherwise: StatusCode) -> AppErr {
    let static_code = failure.code();
    let business_code = failure.error_code();
    let code = if business_code == static_code {
        Cow::Borrowed(static_code)
    } else {
        Cow::Owned(business_code.to_owned())
    };
    AppErr::new(call_failure_status(failure, otherwise), failure.to_string())
        .with_code(code)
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

/// 为错误枚举声明 [`CallFailure`] 与 `From<Error> for AppErr`：`Error::Variant => ("code", Class, STATUS | internal)`。
/// 第三项为 `StatusCode` 常量名时走 [`call_failure_error_of`]；为 `internal` 时走 `AppErr::internal(&error)` 并保留 `code` 与 [`FailureClass`]。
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
