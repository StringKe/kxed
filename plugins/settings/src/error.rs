use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use kxed_plugin_seaorm::sea_orm::DbErr;
use kxed_plugin_seaorm::ErrorCause;
use std::fmt;

/// 运行期设置调用的稳定错误类别。消息只由本 crate 构造，不携带连接串、SQL 或设置的取值。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingsError {
    /// 保存时带的版本不是存储里的当前版本：别处已经保存过这一组，调用方重新读取后再改。
    VersionConflict(String),
    /// 整组序列化后超过 `MAX_SETTINGS_BYTES`。
    TooLarge(String),
    /// 设置表所在的数据库暂时不可达；调用方可重试。
    Unavailable,
    Storage(String),
}

impl SettingsError {
    /// `DbErr` 的 Display 可能带连接串或 SQL，返回值只保留类别，原因写一条 `warn`。
    pub(crate) fn database(operation: &'static str, error: &DbErr) -> Self {
        let cause = ErrorCause::of(error);
        tracing::warn!(
            kind = cause.kind,
            code = cause.code.as_deref(),
            error = cause.detail.as_deref(),
            connection = cause.connection,
            transient = cause.transient,
            operation,
            "settings database call failed"
        );
        if cause.connection || cause.transient {
            Self::Unavailable
        } else {
            Self::Storage(format!("{operation} failed"))
        }
    }
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VersionConflict(group) => write!(
                f,
                "settings `{group}` were saved by someone else; read them again and retry"
            ),
            Self::TooLarge(group) => write!(f, "settings `{group}` are larger than the limit"),
            Self::Unavailable => f.write_str("settings storage is unavailable"),
            Self::Storage(message) => write!(f, "settings storage error: {message}"),
        }
    }
}

impl std::error::Error for SettingsError {}

impl CallFailure for SettingsError {
    fn code(&self) -> &'static str {
        match self {
            Self::VersionConflict(_) => "settings_version_conflict",
            Self::TooLarge(_) => "settings_too_large",
            Self::Unavailable => "settings_unavailable",
            Self::Storage(_) => "settings_failed",
        }
    }

    /// 写入以版本为条件，不可达时原样重发至多得到版本冲突，不会写两次。
    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable => FailureClass::NotExecuted,
            _ => FailureClass::Settled,
        }
    }
}

/// 版本冲突 409、超限 422；`Storage` 的响应体固定，原文只写日志。
impl From<SettingsError> for AppErr {
    #[track_caller]
    fn from(error: SettingsError) -> Self {
        let status = match &error {
            SettingsError::VersionConflict(_) => StatusCode::CONFLICT,
            SettingsError::TooLarge(_) => StatusCode::UNPROCESSABLE_ENTITY,
            SettingsError::Unavailable => {
                return call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE)
            }
            SettingsError::Storage(_) => {
                return AppErr::internal(&error)
                    .with_code(error.code())
                    .with_failure(&error)
            }
        };
        AppErr::new(status, error.to_string())
            .with_code(error.code())
            .with_failure(&error)
    }
}

#[cfg(test)]
mod tests {
    use super::SettingsError;
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

    #[test]
    fn errors_map_to_their_status_and_code() {
        let cases = [
            (
                SettingsError::VersionConflict("billing".to_owned()),
                StatusCode::CONFLICT,
                "settings_version_conflict",
            ),
            (
                SettingsError::TooLarge("billing".to_owned()),
                StatusCode::UNPROCESSABLE_ENTITY,
                "settings_too_large",
            ),
            (
                SettingsError::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "settings_unavailable",
            ),
            (
                SettingsError::Storage("save at 10.0.0.7 failed".to_owned()),
                StatusCode::INTERNAL_SERVER_ERROR,
                "settings_failed",
            ),
        ];
        for (error, status, code) in cases {
            let mapped = AppErr::from(error.clone());
            assert_eq!(
                (mapped.status(), mapped.code()),
                (status, Some(code)),
                "{error:?}"
            );
        }
        let storage = AppErr::from(SettingsError::Storage("save at 10.0.0.7 failed".to_owned()));
        assert_eq!(storage.to_string(), "internal error");
        assert_eq!(SettingsError::Unavailable.class(), FailureClass::NotExecuted);
        assert_eq!(
            SettingsError::VersionConflict("billing".to_owned()).class(),
            FailureClass::Settled
        );
    }
}
