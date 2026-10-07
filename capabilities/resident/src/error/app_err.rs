use super::{ResidentCallError, ResidentError};
use kxed_core::{app_err_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::convert::Infallible;
use std::fmt::{Debug, Display};

impl<E: Debug + Display> CallFailure for ResidentCallError<E> {
    fn code(&self) -> &'static str {
        match self {
            Self::Business(_) => "resident_business",
            Self::Activate(_) => "resident_activate",
            Self::Unavailable => "resident_unavailable",
            Self::Busy => "resident_busy",
            Self::Superseded => "resident_superseded",
            Self::Closed => "resident_closed",
            Self::Timeout => "resident_timeout",
            Self::Interrupted => "resident_interrupted",
            Self::ReplyUndeliverable => "resident_reply_undeliverable",
            Self::TooLarge => "resident_too_large",
            Self::Codec => "resident_codec",
            Self::NotRegistered => "resident_not_registered",
            Self::Panic => "resident_panic",
        }
    }

    /// 业务错误已执行且结局已定，是 `Settled`；`may_have_executed` 仍为 true。
    fn class(&self) -> FailureClass {
        if ResidentCallError::is_retryable(self) {
            FailureClass::NotExecuted
        } else if matches!(self, Self::Business(_)) {
            FailureClass::Settled
        } else if ResidentCallError::may_have_executed(self) {
            FailureClass::Indeterminate
        } else {
            FailureClass::Settled
        }
    }

    fn may_have_executed(&self) -> bool {
        ResidentCallError::may_have_executed(self)
    }
}

impl CallFailure for ResidentError {
    fn code(&self) -> &'static str {
        match self {
            Self::Closed => "resident_closed",
            Self::Unavailable => "resident_unavailable",
            Self::Busy => "resident_busy",
            Self::NotRegistered => "resident_not_registered",
        }
    }

    fn class(&self) -> FailureClass {
        if ResidentError::is_retryable(self) {
            FailureClass::NotExecuted
        } else {
            FailureClass::Settled
        }
    }
}

/// 503 只给确定没进 handler 的结局；owner 可能已执行的结局是 504、502 或 500，
/// 调用方不能凭状态码盲目重发。业务与激活错误按业务自己的转换透传，状态码不改写：
/// handler 提交副作用后再 `?` 到可重试错误时，要自己改成非 503。
impl<E: Into<AppErr>> From<ResidentCallError<E>> for AppErr {
    fn from(error: ResidentCallError<E>) -> Self {
        let fault = match framework_fault(error) {
            Ok(fault) => fault,
            Err(business) => return business.into(),
        };
        let permanent = match fault {
            ResidentCallError::Timeout => StatusCode::GATEWAY_TIMEOUT,
            ResidentCallError::Interrupted | ResidentCallError::ReplyUndeliverable => {
                StatusCode::BAD_GATEWAY
            }
            ResidentCallError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        app_err_of(&fault, permanent)
    }
}

/// 剥出框架结局，使其 `Display` 不再要求业务错误类型实现 `Display`。
fn framework_fault<E>(error: ResidentCallError<E>) -> Result<ResidentCallError<Infallible>, E> {
    Ok(match error {
        ResidentCallError::Business(error) | ResidentCallError::Activate(error) => {
            return Err(error)
        }
        ResidentCallError::Unavailable => ResidentCallError::Unavailable,
        ResidentCallError::Busy => ResidentCallError::Busy,
        ResidentCallError::Superseded => ResidentCallError::Superseded,
        ResidentCallError::Timeout => ResidentCallError::Timeout,
        ResidentCallError::Interrupted => ResidentCallError::Interrupted,
        ResidentCallError::TooLarge => ResidentCallError::TooLarge,
        ResidentCallError::Codec => ResidentCallError::Codec,
        ResidentCallError::ReplyUndeliverable => ResidentCallError::ReplyUndeliverable,
        ResidentCallError::NotRegistered => ResidentCallError::NotRegistered,
        ResidentCallError::Closed => ResidentCallError::Closed,
        ResidentCallError::Panic => ResidentCallError::Panic,
    })
}

impl From<ResidentError> for AppErr {
    fn from(error: ResidentError) -> Self {
        app_err_of(&error, StatusCode::INTERNAL_SERVER_ERROR)
    }
}
