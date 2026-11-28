use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt;
use tower_sessions::session::Error;
use tower_sessions::session_store::Error as StoreError;

/// [`crate::session::Session`] 读写与生命周期操作的错误类型，支持通过 `?` 直接转换为 [`AppErr`]。
/// 存储后端故障映射为可重试的 503 `session_unavailable`；编解码错误映射为不可重试的 500 `session_invalid`。
/// `Display` 与 `Debug` 均脱敏底层错误原文，防止泄露后端连接地址或会话敏感内容。
#[non_exhaustive]
pub struct SessionError {
    error: Error,
}

impl SessionError {
    /// 取出底层的 `tower_sessions::session::Error`。
    pub fn into_inner(self) -> Error {
        self.error
    }

    fn unavailable(&self) -> bool {
        matches!(self.error, Error::Store(StoreError::Backend(_)))
    }

    fn kind(&self) -> &'static str {
        match &self.error {
            Error::SerdeJson(_) => "value",
            Error::Store(StoreError::Encode(_)) => "encode",
            Error::Store(StoreError::Decode(_)) => "decode",
            Error::Store(StoreError::Backend(_)) => "backend",
        }
    }
}

impl From<Error> for SessionError {
    fn from(error: Error) -> Self {
        Self { error }
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(if self.unavailable() {
            "session store is unavailable"
        } else {
            "session data is invalid"
        })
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
        if self.unavailable() {
            "session_unavailable"
        } else {
            "session_invalid"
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
        let detail = format!("session data is invalid kind={}", error.kind());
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
    }
}
