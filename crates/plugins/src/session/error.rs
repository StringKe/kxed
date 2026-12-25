use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode, call_failure_error_of};
use std::fmt;
use tower_sessions_core::session::Error;
use tower_sessions_core::session_store::Error as StoreError;

pub(crate) const RECORD_TOO_LARGE_PREFIX: &str = "session record exceeds ";

/// [`crate::session::Session`] 读写与生命周期操作的错误类型，支持通过 `?` 直接转换为 [`AppErr`]。
/// 存储后端故障映射为可重试的 503 `session_unavailable`；超限映射为 500 `session_record_too_large`；编解码错误映射为 500 `session_invalid`。
/// `Display` 与 `Debug` 均脱敏底层错误原文，防止泄露后端连接地址或会话敏感内容。
#[non_exhaustive]
pub enum SessionError {
    /// 会话记录编码或加密后超过配置体积上限或浏览器 Cookie 4 KiB 护栏。
    RecordTooLarge,
    /// 当前会话后端不支持该操作（如 Cookie 后端不支持服务端并发锁）。
    Unsupported(&'static str),
    /// 底层 `tower_sessions` 存储或编解码错误。
    Store(Error),
}

impl SessionError {
    /// 取出底层的 `tower_sessions_core::session::Error`。
    pub fn into_inner(self) -> Error {
        match self {
            Self::RecordTooLarge => Error::Store(StoreError::Encode(
                "session record exceeds configured size boundary".to_owned(),
            )),
            Self::Unsupported(op) => Error::Store(StoreError::Backend(format!(
                "session operation is unsupported by this backend: {op}"
            ))),
            Self::Store(error) => error,
        }
    }

    fn unavailable(&self) -> bool {
        matches!(self, Self::Store(Error::Store(StoreError::Backend(_))))
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::RecordTooLarge => "record_too_large",
            Self::Unsupported(_) => "unsupported",
            Self::Store(Error::SerdeJson(_)) => "value",
            Self::Store(Error::Store(StoreError::Encode(_))) => "encode",
            Self::Store(Error::Store(StoreError::Decode(_))) => "decode",
            Self::Store(Error::Store(StoreError::Backend(_))) => "backend",
        }
    }
}

impl From<Error> for SessionError {
    fn from(error: Error) -> Self {
        match &error {
            Error::Store(StoreError::Encode(message))
                if message.starts_with(RECORD_TOO_LARGE_PREFIX) =>
            {
                Self::RecordTooLarge
            }
            _ => Self::Store(error),
        }
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RecordTooLarge => formatter.write_str("session record exceeds size limit"),
            Self::Unsupported(op) => write!(formatter, "session operation is not supported: {op}"),
            Self::Store(_) if self.unavailable() => {
                formatter.write_str("session store is unavailable")
            }
            Self::Store(_) => formatter.write_str("session data is invalid"),
        }
    }
}

impl fmt::Debug for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SessionError")
            .field("kind", &self.kind())
            .finish()
    }
}

impl std::error::Error for SessionError {}

impl CallFailure for SessionError {
    fn code(&self) -> &'static str {
        match self {
            Self::RecordTooLarge => "session_record_too_large",
            Self::Unsupported(_) => "session_unsupported",
            Self::Store(_) if self.unavailable() => "session_unavailable",
            Self::Store(_) => "session_invalid",
        }
    }

    fn class(&self) -> FailureClass {
        if self.unavailable() {
            FailureClass::NotExecuted
        } else {
            FailureClass::Settled
        }
    }
}

impl From<SessionError> for AppErr {
    #[track_caller]
    fn from(error: SessionError) -> Self {
        if error.unavailable() {
            return call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE);
        }
        let detail = match &error {
            SessionError::RecordTooLarge => "session record exceeds size limit".to_owned(),
            SessionError::Unsupported(op) => format!("session operation is not supported: {op}"),
            SessionError::Store(_) => format!("session data is invalid kind={}", error.kind()),
        };
        AppErr::internal(detail)
            .with_code(error.code())
            .with_failure(&error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_failures_are_retryable_503_and_data_errors_are_500() {
        let backend = SessionError::from(Error::Store(StoreError::Backend(
            "redis://user:secret@cache".into(),
        )));
        assert_eq!(backend.class(), FailureClass::NotExecuted);
        assert!(!format!("{backend:?}").contains("secret"));
        let response = AppErr::from(backend);
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.code(), Some("session_unavailable"));
        assert!(!response.to_string().contains("secret"));

        let value = serde_json::from_str::<u64>("\"secret\"").unwrap_err();
        for error in [
            Error::Store(StoreError::Decode("secret".into())),
            Error::Store(StoreError::Encode("secret".into())),
            Error::SerdeJson(value),
        ] {
            let error = SessionError::from(error);
            assert_eq!(error.class(), FailureClass::Settled);
            assert!(!error.may_have_executed());
            let response = AppErr::from(error);
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(response.code(), Some("session_invalid"));
            assert_eq!(CallFailure::class(&response), FailureClass::Settled);
            assert!(!response.to_string().contains("secret"));
        }

        let oversized = SessionError::from(Error::Store(StoreError::Encode(format!(
            "{RECORD_TOO_LARGE_PREFIX}4096 bytes"
        ))));
        assert!(matches!(oversized, SessionError::RecordTooLarge));
        let response = AppErr::from(oversized);
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.code(), Some("session_record_too_large"));
    }
}
