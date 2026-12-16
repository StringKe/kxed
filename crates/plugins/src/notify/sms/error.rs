use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt;

/// 短信发送的稳定错误类别。
/// [`Self::Uncertain`] 表示请求已发出但结局不明，固定归类为 `Settled`（绝不触发 Outbox 自动重试导致重复发短信）。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SmsError {
    /// 短信载荷、号码或发件人配置不合法。
    InvalidRequest(String),
    /// 短信服务商永久拒绝本次发送（号码无效、模板审核未过、黑名单或鉴权错误）。
    Rejected {
        provider_code: Option<String>,
        reason: String,
    },
    /// 短信服务商明确未执行且允许退避重试（如限流或网关暂不可用）。
    Unavailable {
        provider_code: Option<String>,
        reason: String,
    },
    /// 发送请求已离开本机但超时、断连或响应无法判定，网关可能已发出短信；严禁自动重试。
    Uncertain { reason: String },
    /// 短信提供商内部非预期故障；为防止重复计费默认不自动重试。
    ProviderFailed(String),
}

impl fmt::Display for SmsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRequest(reason) => write!(f, "invalid sms request: {reason}"),
            Self::Rejected {
                provider_code: Some(code),
                reason,
            } => write!(f, "sms rejected ({code}): {reason}"),
            Self::Rejected {
                provider_code: None,
                reason,
            } => write!(f, "sms rejected: {reason}"),
            Self::Unavailable {
                provider_code: Some(code),
                reason,
            } => write!(f, "sms provider unavailable ({code}): {reason}"),
            Self::Unavailable {
                provider_code: None,
                reason,
            } => write!(f, "sms provider unavailable: {reason}"),
            Self::Uncertain { reason } => {
                write!(
                    f,
                    "sms delivery outcome uncertain (will not retry): {reason}"
                )
            }
            Self::ProviderFailed(reason) => write!(f, "sms provider failed: {reason}"),
        }
    }
}

impl std::error::Error for SmsError {}

impl CallFailure for SmsError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "notify_invalid_request",
            Self::Rejected { .. } => "notify_sms_rejected",
            Self::Unavailable { .. } => "notify_sms_unavailable",
            Self::Uncertain { .. } => "notify_sms_timeout",
            Self::ProviderFailed(_) => "notify_sms_failed",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable { .. } => FailureClass::NotExecuted,
            // Uncertain 与 ProviderFailed 必须归为 Settled，防止 Outbox relay 重试触发重复发短信。
            Self::InvalidRequest(_)
            | Self::Rejected { .. }
            | Self::Uncertain { .. }
            | Self::ProviderFailed(_) => FailureClass::Settled,
        }
    }
}

impl From<SmsError> for AppErr {
    #[track_caller]
    fn from(error: SmsError) -> Self {
        match &error {
            SmsError::InvalidRequest(reason) => {
                AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, reason.clone())
                    .with_code(error.code())
                    .with_failure(&error)
            }
            SmsError::Unavailable { .. } => {
                call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE)
            }
            SmsError::Uncertain { .. } => AppErr::new(
                StatusCode::GATEWAY_TIMEOUT,
                "sms delivery outcome uncertain",
            )
            .with_code(error.code())
            .with_failure(&error),
            SmsError::Rejected { .. } => {
                AppErr::new(StatusCode::BAD_GATEWAY, "sms provider rejected the request")
                    .with_code(error.code())
                    .with_failure(&error)
            }
            SmsError::ProviderFailed(_) => AppErr::internal(&error)
                .with_code(error.code())
                .with_failure(&error),
        }
    }
}
