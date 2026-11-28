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
    /// 设置表所在的数据库暂时不可达，语句没有执行；调用方可重试。
    Unavailable,
    /// 保存的语句发出后断连，这次保存可能已经写入：重读后核对版本与取值，不要原样重发。
    Indeterminate,
    Storage(String),
}

impl SettingsError {
    /// `DbErr` 的 Display 可能带连接串或 SQL，返回值只保留类别，原因写一条 `warn`。
    pub(crate) fn database(operation: &'static str, error: &DbErr) -> Self {
        Self::classify(operation, error, false)
    }

    /// 写入的条件 UPDATE 不幂等：执行期断连按 `Indeterminate`，取不到连接与锁等待、死锁这类被服务端拒绝的仍是 `Unavailable`。
    pub(crate) fn write(operation: &'static str, error: &DbErr) -> Self {
        Self::classify(operation, error, true)
    }

    fn classify(operation: &'static str, error: &DbErr, write: bool) -> Self {
        let cause = ErrorCause::of(error);
        let executing = matches!(error, DbErr::Exec(_) | DbErr::Query(_));
        let lost = cause.connection
            && executing
            && matches!(cause.kind, "io" | "tls" | "protocol" | "worker_crashed");
        tracing::warn!(
            kind = cause.kind,
            code = cause.code.as_deref(),
            error = cause.detail.as_deref(),
            connection = cause.connection,
            transient = cause.transient,
            operation,
            "settings database call failed"
        );
        if write && lost {
            Self::Indeterminate
        } else if cause.connection || cause.transient {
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
            Self::Indeterminate => f.write_str(
                "the settings database connection was lost during the save; it may have been written",
            ),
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
            Self::Indeterminate => "settings_indeterminate",
            Self::Storage(_) => "settings_failed",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable => FailureClass::NotExecuted,
            Self::Indeterminate => FailureClass::Indeterminate,
            _ => FailureClass::Settled,
        }
    }
}

/// 版本冲突 409、超限 422、保存结果未知 504；`Storage` 的响应体固定，原文只写日志。
impl From<SettingsError> for AppErr {
    #[track_caller]
    fn from(error: SettingsError) -> Self {
        let status = match &error {
            SettingsError::VersionConflict(_) => StatusCode::CONFLICT,
            SettingsError::TooLarge(_) => StatusCode::UNPROCESSABLE_ENTITY,
            SettingsError::Unavailable => {
                return call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE)
            }
            SettingsError::Indeterminate => {
                return call_failure_error_of(&error, StatusCode::GATEWAY_TIMEOUT)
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
