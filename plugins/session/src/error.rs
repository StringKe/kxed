use kxed_core::{app_err_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt;
use tower_sessions::session::Error;
use tower_sessions::session_store::Error as StoreError;

/// handler 里 `Session` 读写错误到 `AppErr` 的官方转换：孤儿规则不允许直接实现
/// `From<tower_sessions::session::Error> for AppErr`，所以写 `.map_err(SessionError::from)?`。
/// Display 与 Debug 不含原文：backend 错误可能带存储地址，编解码错误可能带会话内容。
pub struct SessionError {
    error: Error,
}

impl SessionError {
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

/// 会话记录按 id 整体覆盖写入，backend 故障时原样重发安全；编解码失败是数据问题，重发结果相同。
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
            return app_err_of(&error, StatusCode::SERVICE_UNAVAILABLE);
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
        assert!(backend.is_retryable());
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
            assert!(!error.is_retryable());
            assert!(!error.may_have_executed());
            let response = AppErr::from(error);
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(response.code(), Some("session_invalid"));
            assert_eq!(response.retry_class(), FailureClass::Settled);
            assert!(!response.to_string().contains("secret"));
        }
    }
}
