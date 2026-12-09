use crate::cache::CacheError;
use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::time::Duration;

/// 一次性验证码与高熵令牌服务的业务错误或底层存储错误。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OtpError {
    /// 调用方提供的 `purpose`、`target`、`code`、`metadata` 或时限参数不合法。
    #[error("invalid otp input: {reason}")]
    InvalidInput { reason: String },
    /// 指定的 [`OtpFormat`](crate::auth::otp::OtpFormat) 长度或自定义字符集不合法。
    #[error("invalid otp format: {reason}")]
    InvalidFormat { reason: String },
    /// 同一 `purpose` 与 `target` 仍处于重发冷却期内。
    #[error("otp issue cooldown active; retry after {} ms", retry_after.as_millis())]
    Cooldown { retry_after: Duration },
    /// 目标验证码不存在、已被消费、已被吊销或已达尝试上限被清理。
    #[error("otp record not found")]
    NotFound,
    /// 验证码已过有效期。
    #[error("otp has expired")]
    Expired,
    /// 提交的验证码与存储摘要不匹配；`remaining_attempts` 为剩余可试次数。
    #[error("invalid otp code ({remaining_attempts} attempts remaining)")]
    InvalidCode { remaining_attempts: u32 },
    /// 连续错误达到 `max_attempts` 上限，原验证码已立即作废删除。
    #[error("otp attempts exhausted; code invalidated")]
    Locked,
    /// 同一目标并发竞争激烈，获取互斥锁超时。
    #[error("otp operation busy; retry")]
    Busy,
    /// 操作系统密码学随机源不可用。
    #[error("cryptographic randomness unavailable")]
    Entropy,
    /// 底层缓存读写失败。
    #[error(transparent)]
    Cache(#[from] CacheError),
    /// 自定义 [`OtpStore`](crate::auth::otp::OtpStore) 读写失败或存储记录损坏。
    #[error("otp store failed: {message}")]
    Store { message: String },
}

impl CallFailure for OtpError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidInput { .. } => "otp_invalid_input",
            Self::InvalidFormat { .. } => "otp_invalid_format",
            Self::Cooldown { .. } => "otp_rate_limited",
            Self::NotFound => "otp_not_found",
            Self::Expired => "otp_expired",
            Self::InvalidCode { .. } => "otp_invalid_code",
            Self::Locked => "otp_attempts_exhausted",
            Self::Busy => "otp_busy",
            Self::Entropy => "random_unavailable",
            Self::Cache(error) => error.code(),
            Self::Store { .. } => "otp_store_unavailable",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::InvalidInput { .. }
            | Self::InvalidFormat { .. }
            | Self::Cooldown { .. }
            | Self::NotFound
            | Self::Expired
            | Self::InvalidCode { .. }
            | Self::Locked => FailureClass::Settled,
            Self::Busy | Self::Entropy => FailureClass::NotExecuted,
            Self::Store { .. } => FailureClass::Indeterminate,
            Self::Cache(error) => error.class(),
        }
    }
}

impl From<OtpError> for AppErr {
    fn from(error: OtpError) -> Self {
        match error {
            OtpError::Cache(error) => error.into(),
            other => {
                let status = match &other {
                    OtpError::InvalidInput { .. }
                    | OtpError::InvalidFormat { .. }
                    | OtpError::InvalidCode { .. } => StatusCode::BAD_REQUEST,
                    OtpError::NotFound => StatusCode::NOT_FOUND,
                    OtpError::Expired => StatusCode::GONE,
                    OtpError::Cooldown { .. } | OtpError::Locked => StatusCode::TOO_MANY_REQUESTS,
                    OtpError::Busy | OtpError::Entropy | OtpError::Store { .. } => {
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                    OtpError::Cache(_) => unreachable!(),
                };
                call_failure_error_of(&other, status)
            }
        }
    }
}
