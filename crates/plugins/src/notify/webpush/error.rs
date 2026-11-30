use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt;

/// Web Push 投递与配置校验的稳定错误类别；消息不携带私钥与完整订阅凭据。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WebPushError {
    /// VAPID 主题、密钥或有效期配置不合法。
    InvalidConfig(String),
    /// 浏览器订阅对象（`endpoint`、`p256dh` 或 `auth`）不合法或命中私网地址。
    InvalidSubscription(String),
    /// Outbox 中的载荷结构、TTL 或 Topic 字段不合法。
    InvalidRequest(String),
    /// 载荷超过单条 Web Push 明文上限。
    PayloadTooLarge { size: usize, limit: usize },
    /// 本地密钥操作、JWT 签发或 `aes128gcm` 加密失败。
    CryptoFailed(String),
    /// 推送服务永久拒绝本次请求（如 400/401/403/413 或未跟随的 3xx）。
    Rejected { status: u16, reason: String },
    /// 推送服务限流且未提供有效等待时长，可退避重试。
    RateLimited { reason: String },
    /// 推送服务在期限内未完成回包，对方可能已投递。
    Timeout { reason: String },
    /// 推送服务暂时不可达或返回 5xx。
    Unavailable { reason: String },
}

impl fmt::Display for WebPushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(reason) => write!(f, "invalid web push config: {reason}"),
            Self::InvalidSubscription(reason) => {
                write!(f, "invalid web push subscription: {reason}")
            }
            Self::InvalidRequest(reason) => write!(f, "invalid web push request: {reason}"),
            Self::PayloadTooLarge { size, limit } => {
                write!(f, "web push payload size {size} exceeds limit {limit}")
            }
            Self::CryptoFailed(reason) => write!(f, "web push crypto failed: {reason}"),
            Self::Rejected { status, reason } => {
                write!(f, "web push endpoint rejected with {status}: {reason}")
            }
            Self::RateLimited { reason } => write!(f, "web push rate limited: {reason}"),
            Self::Timeout { reason } => write!(f, "web push request timed out: {reason}"),
            Self::Unavailable { reason } => write!(f, "web push endpoint unavailable: {reason}"),
        }
    }
}

impl std::error::Error for WebPushError {}

impl CallFailure for WebPushError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidConfig(_) => "notify_invalid_config",
            Self::InvalidSubscription(_) => "notify_invalid_subscription",
            Self::InvalidRequest(_) => "notify_invalid_request",
            Self::PayloadTooLarge { .. } => "notify_webpush_too_large",
            Self::CryptoFailed(_) => "notify_webpush_failed",
            Self::Rejected { .. } => "notify_webpush_rejected",
            Self::RateLimited { .. } => "notify_webpush_rate_limited",
            Self::Timeout { .. } => "notify_webpush_timeout",
            Self::Unavailable { .. } => "notify_webpush_unavailable",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::RateLimited { .. } | Self::Unavailable { .. } => FailureClass::NotExecuted,
            Self::Timeout { .. } => FailureClass::Indeterminate,
            Self::InvalidConfig(_)
            | Self::InvalidSubscription(_)
            | Self::InvalidRequest(_)
            | Self::PayloadTooLarge { .. }
            | Self::CryptoFailed(_)
            | Self::Rejected { .. } => FailureClass::Settled,
        }
    }
}

impl From<WebPushError> for AppErr {
    #[track_caller]
    fn from(error: WebPushError) -> Self {
        match &error {
            WebPushError::InvalidConfig(reason)
            | WebPushError::InvalidSubscription(reason)
            | WebPushError::InvalidRequest(reason) => {
                AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, reason.clone())
                    .with_code(error.code())
                    .with_failure(&error)
            }
            WebPushError::PayloadTooLarge { .. } => {
                AppErr::new(StatusCode::PAYLOAD_TOO_LARGE, error.to_string())
                    .with_code(error.code())
                    .with_failure(&error)
            }
            WebPushError::RateLimited { .. } | WebPushError::Unavailable { .. } => {
                call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE)
            }
            WebPushError::Timeout { .. } => {
                AppErr::new(StatusCode::GATEWAY_TIMEOUT, "web push request timed out")
                    .with_code(error.code())
                    .with_failure(&error)
            }
            WebPushError::Rejected { .. } => AppErr::new(
                StatusCode::BAD_GATEWAY,
                "web push endpoint rejected the request",
            )
            .with_code(error.code())
            .with_failure(&error),
            WebPushError::CryptoFailed(_) => AppErr::internal(&error)
                .with_code(error.code())
                .with_failure(&error),
        }
    }
}
