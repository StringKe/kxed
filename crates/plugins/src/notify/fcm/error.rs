use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use serde::Deserialize;
use std::fmt;

/// FCM HTTP v1 投递与 OAuth2 鉴权的稳定错误类别；消息不携带私钥、访问令牌或设备令牌原文。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FcmError {
    /// Service Account 配置或私钥 PEM 不合法。
    InvalidConfig(String),
    /// Outbox 中的 FCM 消息体不合法（如缺少目标令牌）。
    InvalidRequest(String),
    /// OAuth2 换票或 FCM 鉴权持续被拒（如私钥错误、账号无权限或重试后仍 401）。
    Denied { reason: String },
    /// FCM 永久拒绝本次请求（如 `INVALID_ARGUMENT`、`SENDER_ID_MISMATCH` 或其他 4xx）。
    Rejected {
        status: u16,
        error_code: Option<String>,
        reason: String,
    },
    /// FCM 配额限流（`QUOTA_EXCEEDED` / 429）且未返回有效 `Retry-After`，可退避重试。
    RateLimited { reason: String },
    /// FCM 或 OAuth2 端点在期限内未完成回包，对方可能已投递。
    Timeout { reason: String },
    /// FCM 或 OAuth2 端点暂时不可达或返回 5xx。
    Unavailable { reason: String },
    /// 本地 RS256 签名失败。
    CryptoFailed(String),
}

impl fmt::Display for FcmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(reason) => write!(f, "invalid fcm config: {reason}"),
            Self::InvalidRequest(reason) => write!(f, "invalid fcm request: {reason}"),
            Self::Denied { reason } => write!(f, "fcm authentication denied: {reason}"),
            Self::Rejected {
                status,
                error_code: Some(code),
                reason,
            } => write!(f, "fcm rejected with {status} ({code}): {reason}"),
            Self::Rejected {
                status,
                error_code: None,
                reason,
            } => write!(f, "fcm rejected with {status}: {reason}"),
            Self::RateLimited { reason } => write!(f, "fcm rate limited: {reason}"),
            Self::Timeout { reason } => write!(f, "fcm request timed out: {reason}"),
            Self::Unavailable { reason } => write!(f, "fcm service unavailable: {reason}"),
            Self::CryptoFailed(reason) => write!(f, "fcm crypto failed: {reason}"),
        }
    }
}

impl std::error::Error for FcmError {}

impl CallFailure for FcmError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidConfig(_) => "notify_invalid_config",
            Self::InvalidRequest(_) => "notify_invalid_request",
            Self::Denied { .. } => "notify_fcm_denied",
            Self::Rejected { .. } => "notify_fcm_rejected",
            Self::RateLimited { .. } => "notify_fcm_rate_limited",
            Self::Timeout { .. } => "notify_fcm_timeout",
            Self::Unavailable { .. } => "notify_fcm_unavailable",
            Self::CryptoFailed(_) => "notify_fcm_failed",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::RateLimited { .. } | Self::Unavailable { .. } => FailureClass::NotExecuted,
            Self::Timeout { .. } => FailureClass::Indeterminate,
            Self::InvalidConfig(_)
            | Self::InvalidRequest(_)
            | Self::Denied { .. }
            | Self::Rejected { .. }
            | Self::CryptoFailed(_) => FailureClass::Settled,
        }
    }
}

impl From<FcmError> for AppErr {
    #[track_caller]
    fn from(error: FcmError) -> Self {
        match &error {
            FcmError::InvalidConfig(reason) | FcmError::InvalidRequest(reason) => {
                AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, reason.clone())
                    .with_code(error.code())
                    .with_failure(&error)
            }
            FcmError::RateLimited { .. } | FcmError::Unavailable { .. } => {
                call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE)
            }
            FcmError::Timeout { .. } => {
                AppErr::new(StatusCode::GATEWAY_TIMEOUT, "fcm request timed out")
                    .with_code(error.code())
                    .with_failure(&error)
            }
            FcmError::Denied { .. } | FcmError::Rejected { .. } => {
                AppErr::new(StatusCode::BAD_GATEWAY, "fcm service rejected the request")
                    .with_code(error.code())
                    .with_failure(&error)
            }
            FcmError::CryptoFailed(_) => AppErr::internal(&error)
                .with_code(error.code())
                .with_failure(&error),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct GoogleRpcError {
    pub(super) fcm_error_code: Option<String>,
    pub(super) status: Option<String>,
    pub(super) message: Option<String>,
}

#[derive(Deserialize)]
struct RpcEnvelope {
    error: RpcBody,
}

#[derive(Deserialize)]
struct RpcBody {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    details: Vec<RpcDetail>,
}

#[derive(Deserialize)]
struct RpcDetail {
    #[serde(rename = "errorCode", default)]
    error_code: Option<String>,
}

pub(super) fn parse_google_rpc_error(body: &[u8]) -> GoogleRpcError {
    let Ok(parsed) = serde_json::from_slice::<RpcEnvelope>(body) else {
        return GoogleRpcError::default();
    };
    let fcm_error_code = parsed
        .error
        .details
        .into_iter()
        .find_map(|item| item.error_code);
    GoogleRpcError {
        fcm_error_code,
        status: parsed.error.status,
        message: parsed.error.message,
    }
}
