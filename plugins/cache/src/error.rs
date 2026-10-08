use kxed_core::{app_err_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt;

/// Display 不回显 key 与值：key 常带用户或租户标识，错误会进日志与 HTTP 错误体。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CacheError {
    /// 共享后端不可达或返回错误；原因按限频写进 warn，不进入返回值。
    Unavailable,
    /// 值超过 Local 的 `cache.max_capacity_bytes` 或 Redis 的 `cache.redis.max_value_bytes`。
    ValueTooLarge,
    /// key 超过 [`MAX_KEY_BYTES`](crate::MAX_KEY_BYTES)。
    KeyTooLarge,
    /// `increment` 的 key 上存的是普通缓存值，或累加结果超出 `i64`。
    NotACounter,
}

impl fmt::Display for CacheError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unavailable => "cache backend is unavailable",
            Self::ValueTooLarge => "cache value exceeds the configured size limit",
            Self::KeyTooLarge => "cache key exceeds the size limit",
            Self::NotACounter => "cache key does not hold a counter or the counter would overflow",
        })
    }
}

impl std::error::Error for CacheError {}

/// 缓存读写按 key 覆盖，后端不可达时原样重发是安全的；超限是确定结论，重发得到同样结果。
impl CallFailure for CacheError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "cache_unavailable",
            Self::ValueTooLarge => "cache_value_too_large",
            Self::KeyTooLarge => "cache_key_too_large",
            Self::NotACounter => "cache_not_a_counter",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable => FailureClass::NotExecuted,
            Self::ValueTooLarge | Self::KeyTooLarge | Self::NotACounter => FailureClass::Settled,
        }
    }
}

impl From<CacheError> for AppErr {
    fn from(error: CacheError) -> Self {
        let status = match error {
            CacheError::ValueTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            CacheError::KeyTooLarge => StatusCode::BAD_REQUEST,
            CacheError::NotACounter => StatusCode::CONFLICT,
            CacheError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        };
        app_err_of(&error, status)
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
                "cache_not_a_counter",
            ),
        ];
        for (error, status, code) in cases {
            assert!(!error.may_have_executed(), "{error:?}");
            assert_eq!(error.is_retryable(), error == CacheError::Unavailable);
            let response = AppErr::from(error);
            assert_eq!(response.status(), status, "{error:?}");
            assert_eq!(response.code(), Some(code));
            assert_eq!(response.to_string(), error.to_string());
        }
    }
}
