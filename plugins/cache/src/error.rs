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
}

impl fmt::Display for CacheError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unavailable => "cache backend is unavailable",
            Self::ValueTooLarge => "cache value exceeds the configured size limit",
            Self::KeyTooLarge => "cache key exceeds the size limit",
        })
    }
}

impl std::error::Error for CacheError {}
