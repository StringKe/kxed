use crate::seaorm::ErrorCause;
use crate::seaorm::sea_orm::DbErr;
use std::fmt;

/// 运行期设置调用的稳定错误类别。消息只由本 crate 构造，不携带连接串、SQL 或设置的取值。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingsError {
    /// 保存时带的版本不是存储里的当前版本：别处已经保存过这一组，调用方重新读取后再改。
    VersionConflict(String),
    /// 整组序列化后超过 `MAX_SETTINGS_BYTES`。
    TooLarge(String),
    /// 存储中的嵌套对象无法按当前类型解析，拒绝保存以免用默认值覆盖原有子字段。
    NestedDecodeFailed {
        group: String,
        fields: Vec<String>,
    },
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
            Self::NestedDecodeFailed { group, fields } => {
                let keys = fields.join(", ");
                write!(
                    f,
                    "settings `{group}` cannot be saved because stored nested object key(s) failed to decode: {keys}; add #[serde(default)] or migrate stored data first"
                )
            }
            Self::Unavailable => f.write_str("settings storage is unavailable"),
            Self::Indeterminate => f.write_str(
                "the settings database connection was lost during the save; it may have been written",
            ),
            Self::Storage(message) => write!(f, "settings storage error: {message}"),
        }
    }
}

impl std::error::Error for SettingsError {}

// 版本冲突 409、超限 422、保存结果未知 504；`Storage` 的响应体固定，原文只写日志。
kxed_core::impl_call_failure!(SettingsError {
    SettingsError::VersionConflict(_) => ("settings_version_conflict", Settled, CONFLICT),
    SettingsError::TooLarge(_) => ("settings_too_large", Settled, UNPROCESSABLE_ENTITY),
    SettingsError::NestedDecodeFailed { .. } => (
        "settings_nested_decode_failed",
        Settled,
        UNPROCESSABLE_ENTITY
    ),
    SettingsError::Unavailable => ("settings_unavailable", NotExecuted, SERVICE_UNAVAILABLE),
    SettingsError::Indeterminate => ("settings_indeterminate", Indeterminate, GATEWAY_TIMEOUT),
    SettingsError::Storage(_) => ("settings_failed", Settled, internal),
});
