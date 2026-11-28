use std::fmt;

/// 有状态认证签发、核验、撤销与存储操作的错误类型。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthError {
    /// 输入参数、主体标识或会话选项不合法。
    Invalid,
    /// 凭据无效、已过期、已被撤销或账户校验未通过。
    Unauthorized,
    /// 单账户并发会话数或全局存储容量达到上限。
    Capacity,
    /// 底层存储、账户校验器或时钟熵源不可用。
    Unavailable,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "invalid authentication input",
            Self::Unauthorized => "authentication is no longer valid",
            Self::Capacity => "authentication session capacity exceeded",
            Self::Unavailable => "authentication storage or validator is unavailable",
        })
    }
}

impl std::error::Error for AuthError {}

/// 存储不可用时重发至多多签一个会话，归 `NotExecuted`；容量用尽要等会话过期或撤销，原样重发得到同样结果。
impl kxed_core::CallFailure for AuthError {
    fn code(&self) -> &'static str {
        match self {
            Self::Invalid => "auth_invalid_request",
            Self::Unauthorized => "unauthorized",
            Self::Capacity => "auth_capacity_exceeded",
            Self::Unavailable => "auth_unavailable",
        }
    }

    fn class(&self) -> kxed_core::FailureClass {
        match self {
            Self::Unavailable => kxed_core::FailureClass::NotExecuted,
            Self::Invalid | Self::Unauthorized | Self::Capacity => kxed_core::FailureClass::Settled,
        }
    }
}

impl From<AuthError> for kxed_core::AppErr {
    fn from(error: AuthError) -> Self {
        use kxed_core::StatusCode;
        let status = match error {
            AuthError::Invalid => StatusCode::BAD_REQUEST,
            AuthError::Unauthorized => StatusCode::UNAUTHORIZED,
            AuthError::Capacity => StatusCode::TOO_MANY_REQUESTS,
            AuthError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        };
        kxed_core::call_failure_error_of(&error, status)
    }
}

#[cfg(test)]
mod tests {
    use super::AuthError;
    use crate::auth::PasswordVerifyError;
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

    #[test]
    fn auth_errors_map_by_their_failure_class() {
        let cases = [
            (
                AuthError::Invalid,
                StatusCode::BAD_REQUEST,
                "auth_invalid_request",
            ),
            (
                AuthError::Unauthorized,
                StatusCode::UNAUTHORIZED,
                "unauthorized",
            ),
            (
                AuthError::Capacity,
                StatusCode::TOO_MANY_REQUESTS,
                "auth_capacity_exceeded",
            ),
            (
                AuthError::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "auth_unavailable",
            ),
        ];
        for (error, status, code) in cases {
            assert!(!error.may_have_executed(), "{error:?}");
            let retried = error.class() == FailureClass::NotExecuted;
            assert_eq!(retried, error == AuthError::Unavailable);
            let response = AppErr::from(error);
            assert_eq!((response.status(), response.code()), (status, Some(code)));
        }
    }

    #[test]
    fn password_errors_hide_the_stored_hash_problem() {
        let rejected = AppErr::from(PasswordVerifyError::HashRejected);
        assert_eq!(rejected.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(rejected.code(), Some("password_hash_rejected"));
        assert_eq!(rejected.to_string(), "internal error");
        let long = AppErr::from(PasswordVerifyError::InputTooLong);
        assert_eq!(
            (long.status(), long.code()),
            (StatusCode::BAD_REQUEST, Some("password_too_long"))
        );
        for busy in [PasswordVerifyError::Busy, PasswordVerifyError::Unavailable] {
            assert_eq!(busy.class(), FailureClass::NotExecuted, "{busy:?}");
            assert_eq!(AppErr::from(busy).status(), StatusCode::SERVICE_UNAVAILABLE);
        }
    }
}
