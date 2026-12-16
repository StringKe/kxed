use crate::http_client::HttpClientError;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt;

/// OAuth2 / OIDC 授权流、JWKS 验签、Telegram Login Widget 与外部身份存储操作的错误类型。
#[non_exhaustive]
#[derive(Debug)]
pub enum OAuthError {
    /// 提供商端点、issuer、client_id 或回调地址配置不合法。
    InvalidConfig { reason: String },
    /// 调用方传入的参数为空或超过字段长度限制。
    InvalidInput { reason: String },
    /// 回调携带的 `state` 与暂存状态不一致。
    StateMismatch,
    /// 暂存授权状态已过期或时间戳异常。
    StateExpired,
    /// 暂存授权状态已被消费，拦截并发或二次重放。
    StateReplayed,
    /// 回调校验的 `redirect_uri` 与发起阶段锁定的 `pending.redirect_uri` 不一致。
    RedirectUriMismatch,
    /// ID Token 中的 `nonce` 缺失或与暂存状态不一致。
    NonceMismatch,
    /// ID Token 格式、算法、头部、签名或标准声明校验失败。
    InvalidToken { reason: String },
    /// Telegram Login Widget 签名校验未通过。
    InvalidSignature,
    /// Telegram Login Widget 的 `auth_date` 超出新鲜度窗口或未来偏移上限。
    AuthDateExpired,
    /// OAuth2 提供商返回了标准协议错误（如 `invalid_grant`、`access_denied`）。
    ProviderError {
        error: String,
        description: Option<String>,
    },
    /// 出站 HTTP 请求（令牌交换、Discovery、JWKS 或 UserInfo）失败。
    Http(HttpClientError),
    /// JWKS 触发强制刷新过于频繁，已触发限频保护。
    JwksRateLimited,
    /// 相同的 `(provider, external_sub)` 已被其他本地主体占用。
    AlreadyLinked,
    /// 当前解绑对象是该主体唯一的登录因子，禁止解绑以防账号自锁。
    LastLoginFactor,
    /// 第三方身份未提供已验证邮箱，禁止按邮箱自动合并到既有本地账号。
    EmailNotVerified,
    /// 未找到指定的外部身份绑定记录。
    NotFound,
    /// 操作系统随机熵源不可用。
    EntropyUnavailable,
    /// 底层身份存储不可用或发生异常。
    StorageUnavailable { reason: String },
}

impl From<HttpClientError> for OAuthError {
    fn from(error: HttpClientError) -> Self {
        Self::Http(error)
    }
}

impl fmt::Display for OAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig { reason } => write!(f, "invalid OAuth provider config: {reason}"),
            Self::InvalidInput { reason } => write!(f, "invalid OAuth input: {reason}"),
            Self::StateMismatch => f.write_str("OAuth state parameter does not match"),
            Self::StateExpired => f.write_str("OAuth authorization state has expired"),
            Self::StateReplayed => f.write_str("OAuth authorization state has already been used"),
            Self::RedirectUriMismatch => {
                f.write_str("OAuth redirect_uri does not match pending state")
            }
            Self::NonceMismatch => f.write_str("OIDC nonce does not match"),
            Self::InvalidToken { reason } => write!(f, "invalid OIDC token: {reason}"),
            Self::InvalidSignature => f.write_str("external login signature verification failed"),
            Self::AuthDateExpired => f.write_str("external login auth_date has expired"),
            Self::ProviderError { error, description } => match description {
                Some(description) => write!(
                    f,
                    "OAuth provider rejected request ({error}): {description}"
                ),
                None => write!(f, "OAuth provider rejected request ({error})"),
            },
            Self::Http(error) => error.fmt(f),
            Self::JwksRateLimited => f.write_str("JWKS refresh rate limit exceeded"),
            Self::AlreadyLinked => {
                f.write_str("external identity is already linked to another account")
            }
            Self::LastLoginFactor => f.write_str("cannot unlink the last remaining login factor"),
            Self::EmailNotVerified => {
                f.write_str("external identity email is missing or not verified")
            }
            Self::NotFound => f.write_str("external identity link was not found"),
            Self::EntropyUnavailable => f.write_str("system entropy source is unavailable"),
            Self::StorageUnavailable { reason } => {
                write!(f, "OAuth identity store is unavailable: {reason}")
            }
        }
    }
}

impl std::error::Error for OAuthError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Http(error) => Some(error),
            _ => None,
        }
    }
}

impl OAuthError {
    pub(crate) fn invalid_config(reason: impl Into<String>) -> Self {
        Self::InvalidConfig {
            reason: reason.into(),
        }
    }

    pub(crate) fn invalid_input(reason: impl Into<String>) -> Self {
        Self::InvalidInput {
            reason: reason.into(),
        }
    }

    pub(crate) fn invalid_token(reason: impl Into<String>) -> Self {
        Self::InvalidToken {
            reason: reason.into(),
        }
    }

    pub(crate) fn storage_unavailable(reason: impl Into<String>) -> Self {
        Self::StorageUnavailable {
            reason: reason.into(),
        }
    }

    fn http_status(&self) -> StatusCode {
        match self {
            Self::InvalidConfig { .. } => StatusCode::INTERNAL_SERVER_ERROR,
            Self::InvalidInput { .. } => StatusCode::BAD_REQUEST,
            Self::StateMismatch
            | Self::StateExpired
            | Self::StateReplayed
            | Self::RedirectUriMismatch
            | Self::NonceMismatch
            | Self::InvalidToken { .. }
            | Self::InvalidSignature
            | Self::AuthDateExpired
            | Self::ProviderError { .. } => StatusCode::UNAUTHORIZED,
            Self::AlreadyLinked | Self::LastLoginFactor => StatusCode::CONFLICT,
            Self::EmailNotVerified => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::JwksRateLimited | Self::EntropyUnavailable | Self::StorageUnavailable { .. } => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            Self::Http(_) => StatusCode::BAD_GATEWAY,
        }
    }

    fn public_message(&self) -> &'static str {
        match self {
            Self::InvalidConfig { .. } => "internal error",
            Self::InvalidInput { .. } => "invalid OAuth request",
            Self::StateMismatch | Self::StateExpired | Self::StateReplayed => {
                "OAuth authorization state is invalid or expired"
            }
            Self::RedirectUriMismatch => "OAuth redirect_uri does not match",
            Self::NonceMismatch | Self::InvalidToken { .. } => "identity token verification failed",
            Self::InvalidSignature | Self::AuthDateExpired => "external login verification failed",
            Self::ProviderError { .. } => "OAuth provider rejected the authorization",
            Self::JwksRateLimited => "identity verification is temporarily rate limited",
            Self::AlreadyLinked => "external identity is already linked to another account",
            Self::LastLoginFactor => "cannot remove the last remaining login method",
            Self::EmailNotVerified => "a verified email is required to link this account",
            Self::NotFound => "external identity link not found",
            Self::EntropyUnavailable | Self::StorageUnavailable { .. } => {
                "authentication service is unavailable"
            }
            Self::Http(_) => "upstream identity provider failed",
        }
    }
}

impl CallFailure for OAuthError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidConfig { .. } => "auth_invalid_oauth_config",
            Self::InvalidInput { .. } => "auth_invalid_oauth_input",
            Self::StateMismatch => "auth_oauth_state_mismatch",
            Self::StateExpired => "auth_oauth_state_expired",
            Self::StateReplayed => "auth_oauth_state_rejected",
            Self::RedirectUriMismatch => "auth_oauth_redirect_uri_mismatch",
            Self::NonceMismatch => "auth_oauth_nonce_mismatch",
            Self::InvalidToken { .. } => "auth_invalid_oauth_token",
            Self::InvalidSignature => "auth_oauth_signature_rejected",
            Self::AuthDateExpired => "auth_oauth_auth_date_expired",
            Self::ProviderError { .. } => "auth_oauth_provider_rejected",
            Self::Http(error) => error.code(),
            Self::JwksRateLimited => "auth_oauth_jwks_rate_limited",
            Self::AlreadyLinked => "auth_oauth_conflict",
            Self::LastLoginFactor => "auth_oauth_last_factor_forbidden",
            Self::EmailNotVerified => "auth_oauth_email_rejected",
            Self::NotFound => "auth_oauth_not_found",
            Self::EntropyUnavailable => "random_unavailable",
            Self::StorageUnavailable { .. } => "auth_oauth_storage_unavailable",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Http(error) => error.class(),
            Self::JwksRateLimited | Self::EntropyUnavailable | Self::StorageUnavailable { .. } => {
                FailureClass::NotExecuted
            }
            Self::InvalidConfig { .. }
            | Self::InvalidInput { .. }
            | Self::StateMismatch
            | Self::StateExpired
            | Self::StateReplayed
            | Self::RedirectUriMismatch
            | Self::NonceMismatch
            | Self::InvalidToken { .. }
            | Self::InvalidSignature
            | Self::AuthDateExpired
            | Self::ProviderError { .. }
            | Self::AlreadyLinked
            | Self::LastLoginFactor
            | Self::EmailNotVerified
            | Self::NotFound => FailureClass::Settled,
        }
    }

    fn may_have_executed(&self) -> bool {
        match self {
            Self::Http(error) => error.may_have_executed(),
            _ => false,
        }
    }
}

impl From<OAuthError> for AppErr {
    fn from(error: OAuthError) -> Self {
        if let OAuthError::Http(http_error) = error {
            return AppErr::from(http_error);
        }
        tracing::warn!(error = %error, code = error.code(), "OAuth operation failed");
        let status = kxed_core::call_failure_status(&error, error.http_status());
        AppErr::new(status, error.public_message())
            .with_code(error.code())
            .with_failure(&error)
    }
}
