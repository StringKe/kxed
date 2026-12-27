use crate::notify::{Recipient, Sent};
use crate::seaorm::ErrorCause;
use crate::seaorm::sea_orm::DbErr;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode, call_failure_error_of};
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
    /// 逐条批量发送（`NotifyMany::send_individually`）中至少有一个收件人写入失败。
    /// `outcomes` 按原始收件人顺序保留每个收件人的独立结果，便于调用方仅重试失败项。
    BatchFailed {
        outcomes: Vec<(Recipient, Result<Sent, NotifyError>)>,
    },
}

impl NotifyError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidRequest(message.into())
    }

    /// 逐条批量发送存在失败项时，返回按原始收件人顺序排列的逐项结果。
    pub fn batch_outcomes(&self) -> Option<&[(Recipient, Result<Sent, NotifyError>)]> {
        match self {
            Self::BatchFailed { outcomes } => Some(outcomes),
            _ => None,
        }
    }

    /// 消费错误并取出逐条批量发送的逐项结果。
    pub fn into_batch_outcomes(self) -> Option<Vec<(Recipient, Result<Sent, NotifyError>)>> {
        match self {
            Self::BatchFailed { outcomes } => Some(outcomes),
            _ => None,
        }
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
            Self::BatchFailed { outcomes } => {
                let failed = outcomes.iter().filter(|(_, res)| res.is_err()).count();
                write!(
                    f,
                    "notification batch failed for {failed} of {} recipients",
                    outcomes.len()
                )
            }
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
            Self::Storage(_) | Self::BatchFailed { .. } => "notify_failed",
        }
    }

    /// 不可达时语句没有执行；带 `.within` 的写入随调用方事务回滚，原样重发是安全的。
    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable => FailureClass::NotExecuted,
            Self::BatchFailed { outcomes }
                if !outcomes.is_empty()
                    && outcomes
                        .iter()
                        .all(|(_, res)| matches!(res, Err(Self::Unavailable))) =>
            {
                FailureClass::NotExecuted
            }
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
            NotifyError::NotRegistered
            | NotifyError::Storage(_)
            | NotifyError::BatchFailed { .. } => AppErr::internal(&error)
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

        let user =
            crate::notify::Recipient::user_of(kxed_core::GuardName::new("user").unwrap(), "1");
        let partial = NotifyError::BatchFailed {
            outcomes: vec![
                (
                    user.clone(),
                    Ok(crate::notify::Sent {
                        id: "001".to_owned(),
                        channels: crate::notify::Channels::new().database(),
                    }),
                ),
                (user.clone(), Err(NotifyError::Storage("boom".to_owned()))),
            ],
        };
        assert_eq!(partial.class(), FailureClass::Settled);
        assert_eq!(
            partial.to_string(),
            "notification batch failed for 1 of 2 recipients"
        );
        assert_eq!(partial.batch_outcomes().map(<[_]>::len), Some(2));
        let partial_app = AppErr::from(partial);
        assert_eq!(partial_app.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(partial_app.code(), Some("notify_failed"));

        let all_unavailable = NotifyError::BatchFailed {
            outcomes: vec![(user, Err(NotifyError::Unavailable))],
        };
        assert_eq!(all_unavailable.class(), FailureClass::NotExecuted);
    }
}
