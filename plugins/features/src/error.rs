use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use kxed_plugin_seaorm::sea_orm::DbErr;
use kxed_plugin_seaorm::ErrorCause;
use std::fmt;

/// 功能开关调用的稳定错误类别。消息只由本 crate 构造，不携带连接串或 SQL。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FeaturesError {
    /// 应用没有注册 `FeaturesPlugin`。
    NotRegistered,
    /// 这个名字没有经 `FeaturesPlugin::with_feature` 声明。
    UnknownFeature(String),
    /// scope 为空或超过 `MAX_SCOPE_BYTES`。
    InvalidScope(String),
    /// 覆盖表已满时拒绝新增 scope；既存行超过 `MAX_OVERRIDES` 时拒绝加载整份快照。
    OverridesExhausted,
    /// `require_feature` 判定这个开关对当前请求关闭。
    Denied(String),
    /// 覆盖表所在的数据库暂时不可达；调用方可重试。
    Unavailable,
    Storage(String),
}

impl FeaturesError {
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
            "feature flag database call failed"
        );
        if cause.connection || cause.transient {
            Self::Unavailable
        } else {
            Self::Storage(format!("{operation} failed"))
        }
    }
}

impl fmt::Display for FeaturesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRegistered => f.write_str("FeaturesPlugin is not registered"),
            Self::UnknownFeature(name) => write!(
                f,
                "feature `{name}` is not declared with FeaturesPlugin::with_feature"
            ),
            Self::InvalidScope(message) => write!(f, "invalid feature scope: {message}"),
            Self::OverridesExhausted => f.write_str("the feature override table is full"),
            Self::Denied(_) => f.write_str("not found"),
            Self::Unavailable => f.write_str("feature flag storage is unavailable"),
            Self::Storage(message) => write!(f, "feature flag storage error: {message}"),
        }
    }
}

impl std::error::Error for FeaturesError {}

impl CallFailure for FeaturesError {
    fn code(&self) -> &'static str {
        match self {
            Self::NotRegistered => "state_not_registered",
            Self::UnknownFeature(_) => "feature_not_registered",
            Self::InvalidScope(_) => "feature_invalid_scope",
            Self::OverridesExhausted => "feature_overrides_exhausted",
            Self::Denied(_) => "feature_denied",
            Self::Unavailable => "feature_unavailable",
            Self::Storage(_) => "feature_failed",
        }
    }

    /// 写入是按主键的 upsert，不可达时原样重发是安全的。
    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable => FailureClass::NotExecuted,
            _ => FailureClass::Settled,
        }
    }
}

/// 关闭的开关回 404 `feature_denied`，响应体带这个 code，客户端能与未匹配路由的 404 区分；`Storage` 的响应体固定，原文只写日志。
impl From<FeaturesError> for AppErr {
    #[track_caller]
    fn from(error: FeaturesError) -> Self {
        let status = match &error {
            FeaturesError::Denied(_) => StatusCode::NOT_FOUND,
            FeaturesError::InvalidScope(_) => StatusCode::BAD_REQUEST,
            FeaturesError::OverridesExhausted => StatusCode::CONFLICT,
            FeaturesError::Unavailable => {
                return call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE)
            }
            FeaturesError::NotRegistered
            | FeaturesError::UnknownFeature(_)
            | FeaturesError::Storage(_) => {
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
    use super::FeaturesError;
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

    #[test]
    fn errors_map_to_their_status_and_code() {
        let cases = [
            (
                FeaturesError::Denied("beta".to_owned()),
                StatusCode::NOT_FOUND,
                "feature_denied",
            ),
            (
                FeaturesError::InvalidScope("empty".to_owned()),
                StatusCode::BAD_REQUEST,
                "feature_invalid_scope",
            ),
            (
                FeaturesError::OverridesExhausted,
                StatusCode::CONFLICT,
                "feature_overrides_exhausted",
            ),
            (
                FeaturesError::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "feature_unavailable",
            ),
            (
                FeaturesError::UnknownFeature("beta".to_owned()),
                StatusCode::INTERNAL_SERVER_ERROR,
                "feature_not_registered",
            ),
            (
                FeaturesError::Storage("load at 10.0.0.7 failed".to_owned()),
                StatusCode::INTERNAL_SERVER_ERROR,
                "feature_failed",
            ),
            (
                FeaturesError::NotRegistered,
                StatusCode::INTERNAL_SERVER_ERROR,
                "state_not_registered",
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
        let denied = AppErr::from(FeaturesError::Denied("beta".to_owned()));
        assert_eq!(denied.to_string(), "not found");
        let storage = AppErr::from(FeaturesError::Storage("load at 10.0.0.7 failed".to_owned()));
        assert_eq!(storage.to_string(), "internal error");
        assert_eq!(
            FeaturesError::Unavailable.class(),
            FailureClass::NotExecuted
        );
        assert_eq!(
            FeaturesError::OverridesExhausted.class(),
            FailureClass::Settled
        );
    }
}
