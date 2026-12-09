use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt;

/// 缓存与互斥锁操作失败类型；`Display` 不回显键名与载荷以避免泄露业务标识。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CacheError {
    /// 命令确定没有执行：后端不可达、读或幂等写失败，或进程内锁表已满时新 key 的取锁；原因写进 warn，不进入返回值。
    Unavailable,
    /// `increment` 或 `insert_if_absent` 已发出后超时或断连，服务端可能已经执行，原样重发会重复累加或误判租约。
    Indeterminate,
    /// 值超过 Local 的 `cache.max_capacity_bytes` 或 Redis 的 `cache.redis.max_value_bytes`。
    ValueTooLarge,
    /// key 超过 [`MAX_KEY_BYTES`](crate::cache::MAX_KEY_BYTES)。
    KeyTooLarge,
    /// `increment` 的 key 上存的是普通缓存值，或累加结果超出 `i64`。
    NotACounter,
    /// [`Cache::block`](crate::cache::Cache::block) 在 `wait` 内一直没取到锁：命令确定没有写入，锁仍在别人手里。
    LockTimeout,
    /// 调用方传入了非法参数（例如空冷却键或零时长冷却窗口）。
    InvalidArgument,
}

impl fmt::Display for CacheError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unavailable => "cache backend is unavailable",
            Self::Indeterminate => "cache write outcome is unknown",
            Self::ValueTooLarge => "cache value exceeds the configured size limit",
            Self::KeyTooLarge => "cache key exceeds the size limit",
            Self::NotACounter => "cache key does not hold a counter or the counter would overflow",
            Self::LockTimeout => "cache lock is still held by another owner after the wait",
            Self::InvalidArgument => "cache operation received an invalid argument",
        })
    }
}

impl std::error::Error for CacheError {}

/// `Unavailable` 只用于确定没执行或按 key 覆盖的操作，原样重发安全；计数与条件写结局未知时是 `Indeterminate`，只有调用方自己保证幂等才能重发。超限是确定结论，重发得到同样结果。
impl CallFailure for CacheError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "cache_unavailable",
            Self::Indeterminate => "cache_indeterminate",
            Self::ValueTooLarge => "cache_value_too_large",
            Self::KeyTooLarge => "cache_key_too_large",
            Self::NotACounter => "cache_type_mismatch",
            Self::LockTimeout => "cache_lock_timeout",
            Self::InvalidArgument => "cache_invalid_argument",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable | Self::LockTimeout => FailureClass::NotExecuted,
            Self::Indeterminate => FailureClass::Indeterminate,
            Self::ValueTooLarge
            | Self::KeyTooLarge
            | Self::NotACounter
            | Self::InvalidArgument => FailureClass::Settled,
        }
    }
}

impl From<CacheError> for AppErr {
    fn from(error: CacheError) -> Self {
        let status = match error {
            CacheError::ValueTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            CacheError::KeyTooLarge | CacheError::InvalidArgument => StatusCode::BAD_REQUEST,
            CacheError::NotACounter => StatusCode::CONFLICT,
            CacheError::Unavailable | CacheError::LockTimeout => StatusCode::SERVICE_UNAVAILABLE,
            CacheError::Indeterminate => StatusCode::GATEWAY_TIMEOUT,
        };
        call_failure_error_of(&error, status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_errors_map_by_their_failure_class() {
        let cases = [
            (
                CacheError::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "cache_unavailable",
            ),
            (
                CacheError::ValueTooLarge,
                StatusCode::PAYLOAD_TOO_LARGE,
                "cache_value_too_large",
            ),
            (
                CacheError::KeyTooLarge,
                StatusCode::BAD_REQUEST,
                "cache_key_too_large",
            ),
            (
                CacheError::NotACounter,
                StatusCode::CONFLICT,
                "cache_type_mismatch",
            ),
            (
                CacheError::LockTimeout,
                StatusCode::SERVICE_UNAVAILABLE,
                "cache_lock_timeout",
            ),
        ];
        for (error, status, code) in cases {
            assert!(!error.may_have_executed(), "{error:?}");
            assert_eq!(
                error.class() == FailureClass::NotExecuted,
                matches!(error, CacheError::Unavailable | CacheError::LockTimeout)
            );
            let response = AppErr::from(error);
            assert_eq!(response.status(), status, "{error:?}");
            assert_eq!(response.code(), Some(code));
            assert_eq!(response.to_string(), error.to_string());
        }
    }

    #[test]
    fn an_unknown_write_outcome_is_not_resent_and_not_503() {
        let error = CacheError::Indeterminate;
        assert!(error.may_have_executed());
        assert_eq!(error.class(), FailureClass::Indeterminate);
        assert!(!error.class().can_retry(false));
        let response = AppErr::from(error);
        assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
        assert_eq!(response.code(), Some("cache_indeterminate"));
    }
}
