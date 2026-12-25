use kxed_core::http::extract::Json;
use kxed_core::http::header::{CACHE_CONTROL, PRAGMA, WWW_AUTHENTICATE};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderValue, StatusCode};
use serde::Serialize;
use thiserror::Error;

/// RFC 6749 / RFC 6750 / RFC 7591 / RFC 8628 / OIDC Core 协议错误码。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OAuthErrorCode {
    InvalidRequest,
    InvalidClient,
    InvalidGrant,
    UnauthorizedClient,
    UnsupportedGrantType,
    UnsupportedResponseType,
    InvalidScope,
    AccessDenied,
    ServerError,
    TemporarilyUnavailable,
    InvalidToken,
    InsufficientScope,
    LoginRequired,
    ConsentRequired,
    InteractionRequired,
    InvalidRedirectUri,
    InvalidClientMetadata,
    AuthorizationPending,
    SlowDown,
    ExpiredToken,
}

impl OAuthErrorCode {
    /// 返回 RFC 规范定义的线上传输错误码字符串。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::InvalidClient => "invalid_client",
            Self::InvalidGrant => "invalid_grant",
            Self::UnauthorizedClient => "unauthorized_client",
            Self::UnsupportedGrantType => "unsupported_grant_type",
            Self::UnsupportedResponseType => "unsupported_response_type",
            Self::InvalidScope => "invalid_scope",
            Self::AccessDenied => "access_denied",
            Self::ServerError => "server_error",
            Self::TemporarilyUnavailable => "temporarily_unavailable",
            Self::InvalidToken => "invalid_token",
            Self::InsufficientScope => "insufficient_scope",
            Self::LoginRequired => "login_required",
            Self::ConsentRequired => "consent_required",
            Self::InteractionRequired => "interaction_required",
            Self::InvalidRedirectUri => "invalid_redirect_uri",
            Self::InvalidClientMetadata => "invalid_client_metadata",
            Self::AuthorizationPending => "authorization_pending",
            Self::SlowDown => "slow_down",
            Self::ExpiredToken => "expired_token",
        }
    }

    /// 返回该错误码在 JSON 协议端点上的标准 HTTP 状态码。
    pub const fn status_code(self) -> StatusCode {
        match self {
            Self::InvalidClient | Self::InvalidToken => StatusCode::UNAUTHORIZED,
            Self::InsufficientScope | Self::AccessDenied => StatusCode::FORBIDDEN,
            Self::ServerError => StatusCode::INTERNAL_SERVER_ERROR,
            Self::TemporarilyUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::BAD_REQUEST,
        }
    }
}

/// OAuth 2.1 / OIDC 服务端与资源服务器校验错误类型。
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum OAuthProviderError {
    #[error("{code:?}: {description}")]
    Protocol {
        code: OAuthErrorCode,
        description: String,
    },
    #[error("invalid OAuth provider configuration: {0}")]
    InvalidConfig(String),
    #[error("OAuth provider signing key error: {0}")]
    SigningKey(String),
    #[error("OAuth provider storage unavailable: {0}")]
    StorageUnavailable(String),
    #[error("OAuth provider rate limited")]
    RateLimited,
    #[error("OAuth provider entropy unavailable")]
    EntropyUnavailable,
    #[error("OAuth provider internal error: {0}")]
    Internal(String),
}

impl OAuthProviderError {
    /// 构造标准 OAuth/OIDC 协议错误。
    pub fn protocol(code: OAuthErrorCode, description: impl Into<String>) -> Self {
        Self::Protocol {
            code,
            description: description.into(),
        }
    }

    /// 构造配置错误。
    pub fn invalid_config(message: impl Into<String>) -> Self {
        Self::InvalidConfig(message.into())
    }

    /// 构造签名密钥错误。
    pub fn signing_key(message: impl Into<String>) -> Self {
        Self::SigningKey(message.into())
    }

    /// 构造底层存储不可用错误。
    pub fn storage_unavailable(message: impl Into<String>) -> Self {
        Self::StorageUnavailable(message.into())
    }

    /// 构造内部错误。
    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(message.into())
    }

    /// 提取对应的 RFC 错误码与安全错误描述。
    pub fn rfc_error(&self) -> (OAuthErrorCode, &str) {
        match self {
            Self::Protocol { code, description } => (*code, description.as_str()),
            Self::RateLimited => (
                OAuthErrorCode::TemporarilyUnavailable,
                "too many requests, please retry later",
            ),
            Self::StorageUnavailable(_) => (
                OAuthErrorCode::TemporarilyUnavailable,
                "authorization storage temporarily unavailable",
            ),
            Self::InvalidConfig(_)
            | Self::SigningKey(_)
            | Self::EntropyUnavailable
            | Self::Internal(_) => (OAuthErrorCode::ServerError, "internal authorization error"),
        }
    }

    /// 转换为 OAuth 协议端点的 RFC JSON 响应（带 `Cache-Control: no-store`）。
    pub fn into_oauth_response(self) -> Response {
        let (code, description) = self.rfc_error();
        let status = match self {
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            _ => code.status_code(),
        };
        let body = OAuthErrorBody {
            error: code.as_str(),
            error_description: description,
        };
        let mut response = (status, Json(body)).into_response();
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
            .headers_mut()
            .insert(PRAGMA, HeaderValue::from_static("no-cache"));
        if code == OAuthErrorCode::InvalidClient {
            response
                .headers_mut()
                .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Basic"));
        }
        response
    }

    /// 转换为资源服务器 / UserInfo 的 RFC 6750 Bearer 错误响应（可选附带 RFC 9728 `resource_metadata`）。
    pub fn into_bearer_response(self, resource_metadata: Option<&str>) -> Response {
        let (code, description) = self.rfc_error();
        let status = match self {
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            _ => code.status_code(),
        };
        let body = OAuthErrorBody {
            error: code.as_str(),
            error_description: description,
        };
        let mut response = (status, Json(body)).into_response();
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Some(value) = bearer_www_authenticate_header_value(
            Some(code),
            Some(description),
            resource_metadata,
            None,
        ) {
            response.headers_mut().insert(WWW_AUTHENTICATE, value);
        }
        response
    }
}

/// 生成符合 RFC 6750 与 RFC 9728 的标准 401/403 `WWW-Authenticate` Bearer 挑战头文本。
pub fn bearer_www_authenticate_header(
    code: Option<OAuthErrorCode>,
    description: Option<&str>,
    resource_metadata: Option<&str>,
    scope: Option<&str>,
) -> String {
    let mut parts = Vec::new();
    if let Some(code) = code {
        parts.push(format!("error=\"{}\"", code.as_str()));
    }
    if let Some(desc) = description.filter(|s| !s.trim().is_empty()) {
        parts.push(format!(
            "error_description=\"{}\"",
            sanitize_header_param(desc)
        ));
    }
    if let Some(scope) = scope.filter(|s| !s.trim().is_empty()) {
        parts.push(format!("scope=\"{}\"", sanitize_header_param(scope)));
    }
    if let Some(uri) = resource_metadata.filter(|s| !s.trim().is_empty()) {
        parts.push(format!(
            "resource_metadata=\"{}\"",
            sanitize_header_param(uri)
        ));
    }
    if parts.is_empty() {
        "Bearer".to_owned()
    } else {
        format!("Bearer {}", parts.join(", "))
    }
}

/// 生成可直接写入 HTTP 响应头的 RFC 6750 / RFC 9728 `WWW-Authenticate` [`HeaderValue`]。
pub fn bearer_www_authenticate_header_value(
    code: Option<OAuthErrorCode>,
    description: Option<&str>,
    resource_metadata: Option<&str>,
    scope: Option<&str>,
) -> Option<HeaderValue> {
    let raw = bearer_www_authenticate_header(code, description, resource_metadata, scope);
    HeaderValue::from_str(&raw).ok()
}

#[derive(Serialize)]
struct OAuthErrorBody<'a> {
    error: &'a str,
    error_description: &'a str,
}

fn sanitize_header_param(input: &str) -> String {
    input
        .chars()
        .filter(|ch| ch.is_ascii_graphic() || *ch == ' ')
        .map(|ch| match ch {
            '"' | '\\' => '\'',
            other => other,
        })
        .collect()
}
