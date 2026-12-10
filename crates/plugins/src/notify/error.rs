use crate::seaorm::sea_orm::DbErr;
use crate::seaorm::ErrorCause;
use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use kxed_utils::log_gate::LogWindow;
use std::fmt;

/// 通知调用的稳定错误类别。消息只由本 crate 构造，不携带连接串、SQL 或通知正文。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotifyError {
    /// 应用没有注册 `NotifyPlugin`。
    NotRegistered,
    /// 通知所在的数据库暂时不可达；调用方可重试。
    Unavailable,
    /// 通知名、收件人、通道或正文不符合约束，重试不会成功。
    InvalidRequest(String),
    Storage(String),
}

impl NotifyError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidRequest(message.into())
    }

    /// `DbErr` 的 Display 可能带连接串或 SQL，日志与返回值都只保留类别。连接层故障与锁等待、BUSY 这类暂时性错误归为 `Unavailable`，relay 不因数据库抖动消耗尝试次数。
    pub(crate) fn database(operation: &'static str, error: &DbErr) -> Self {
        static GATE: LogWindow = LogWindow::default_window();
        let cause = ErrorCause::of(error);
        if let Some(suppressed) = GATE.admit_now() {
            tracing::warn!(
                kind = cause.kind,
                code = cause.code.as_deref(),
                error = cause.detail.as_deref(),
                connection = cause.connection,
                transient = cause.transient,
                operation,
                suppressed,
                "notify database call failed"
            );
        }
        if cause.connection || cause.transient {
            Self::Unavailable
        } else {
            Self::Storage(format!("{operation} failed"))
        }
    }
}

impl fmt::Display for NotifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRegistered => f.write_str("NotifyPlugin is not registered"),
            Self::Unavailable => f.write_str("notification storage is unavailable"),
            Self::InvalidRequest(message) => write!(f, "invalid notification: {message}"),
            Self::Storage(message) => write!(f, "notification storage error: {message}"),
        }
    }
}

impl std::error::Error for NotifyError {}

impl CallFailure for NotifyError {
    fn code(&self) -> &'static str {
        match self {
            Self::NotRegistered => "state_not_registered",
            Self::Unavailable => "notify_unavailable",
            Self::InvalidRequest(_) => "notify_invalid_request",
            Self::Storage(_) => "notify_failed",
        }
    }

    /// 不可达时语句没有执行；带 `.within` 的写入随调用方事务回滚，原样重发是安全的。
    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable => FailureClass::NotExecuted,
            _ => FailureClass::Settled,
        }
    }
}

/// `InvalidRequest` 的说明给调用方改请求用；`Storage` 的响应体固定，原文只写日志。
impl From<NotifyError> for AppErr {
    #[track_caller]
    fn from(error: NotifyError) -> Self {
        match &error {
            NotifyError::InvalidRequest(message) => {
                AppErr::new(StatusCode::BAD_REQUEST, message.clone())
                    .with_code(error.code())
                    .with_failure(&error)
            }
            NotifyError::NotRegistered | NotifyError::Storage(_) => AppErr::internal(&error)
                .with_code(error.code())
                .with_failure(&error),
            NotifyError::Unavailable => {
                call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::NotifyError;
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

    #[test]
    fn errors_map_by_their_failure_class() {
        let invalid = AppErr::from(NotifyError::invalid("body exceeds 16384 bytes"));
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_eq!(invalid.code(), Some("notify_invalid_request"));
        assert_eq!(invalid.to_string(), "body exceeds 16384 bytes");

        let storage = AppErr::from(NotifyError::Storage("insert at 10.0.0.7 failed".to_owned()));
        assert_eq!(storage.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(storage.code(), Some("notify_failed"));
        assert_eq!(storage.to_string(), "internal error");

        assert_eq!(NotifyError::Unavailable.class(), FailureClass::NotExecuted);
        let unavailable = AppErr::from(NotifyError::Unavailable);
        assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.code(), Some("notify_unavailable"));

        let missing = AppErr::from(NotifyError::NotRegistered);
        assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(missing.code(), Some("state_not_registered"));
    }
}
