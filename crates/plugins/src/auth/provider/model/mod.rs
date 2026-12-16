mod wire;

pub use wire::{
    AuthorizationServerMetadata, DeviceAuthorizationResponse, DynamicClientRegistrationRequest,
    DynamicClientRegistrationResponse, IntrospectionResponse, ProtectedResourceMetadata,
    TokenIssueResponse,
};

use super::AccessTokenFormat;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const GRANT_AUTHORIZATION_CODE: &str = "authorization_code";
pub const GRANT_REFRESH_TOKEN: &str = "refresh_token";
pub const GRANT_CLIENT_CREDENTIALS: &str = "client_credentials";
pub const GRANT_DEVICE_CODE: &str = "urn:ietf:params:oauth:grant-type:device_code";
pub const BACKCHANNEL_LOGOUT_EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";

/// 持久化的 OAuth 客户端模型（静态与动态注册统一数据结构）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredClient {
    pub client_id: String,
    pub client_name: String,
    pub client_secret_hash: Option<String>,
    pub is_confidential: bool,
    pub is_active: bool,
    pub skip_consent: bool,
    pub access_token_format: Option<AccessTokenFormat>,
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub grant_types: Vec<String>,
    pub response_types: Vec<String>,
    pub allowed_scopes: Vec<String>,
    pub audiences: Vec<String>,
    pub backchannel_logout_uri: Option<String>,
    pub is_dynamic: bool,
    pub created_at: i64,
}

impl StoredClient {
    /// 精确匹配回调 `redirect_uri`（逐字节相等，严禁通配）。
    pub fn allows_redirect_uri(&self, uri: &str) -> bool {
        self.redirect_uris.iter().any(|allowed| allowed == uri)
    }

    /// 精确匹配登出回跳 `post_logout_redirect_uri`。
    pub fn allows_post_logout_redirect_uri(&self, uri: &str) -> bool {
        self.post_logout_redirect_uris
            .iter()
            .any(|allowed| allowed == uri)
    }

    /// 检查是否允许指定 `grant_type`。
    pub fn allows_grant_type(&self, grant: &str) -> bool {
        self.grant_types.iter().any(|allowed| allowed == grant)
    }

    /// 检查是否允许指定 `response_type`。
    pub fn allows_response_type(&self, response_type: &str) -> bool {
        self.response_types
            .iter()
            .any(|allowed| allowed == response_type)
    }
}

/// 一次性授权码记录（只存 `code_hash`，不落明文授权码）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAuthCode {
    pub code_hash: String,
    pub grant_id: String,
    pub client_id: String,
    pub subject: String,
    pub sid: Option<String>,
    pub redirect_uri: String,
    pub scope: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
    pub nonce: Option<String>,
    pub auth_time: i64,
    pub acr: Option<String>,
    pub amr: Vec<String>,
    pub tenant: Option<String>,
    pub expires_at: i64,
    pub consumed_at: Option<i64>,
}

/// 持久化令牌类型分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoredTokenKind {
    AccessJwt,
    AccessOpaque,
    Refresh,
}

impl StoredTokenKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AccessJwt => "access_jwt",
            Self::AccessOpaque => "access_opaque",
            Self::Refresh => "refresh",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "access_jwt" => Some(Self::AccessJwt),
            "access_opaque" => Some(Self::AccessOpaque),
            "refresh" => Some(Self::Refresh),
            _ => None,
        }
    }
}

/// 持久化令牌记录（覆盖 JWT `jti`、Opaque access token 与 Refresh 轮换链）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredToken {
    pub token_hash: String,
    pub token_kind: StoredTokenKind,
    pub grant_id: String,
    pub family_id: String,
    pub parent_token_hash: Option<String>,
    pub client_id: String,
    pub subject: Option<String>,
    pub sid: Option<String>,
    pub scope: String,
    pub audience: Vec<String>,
    pub auth_time: Option<i64>,
    pub acr: Option<String>,
    pub amr: Vec<String>,
    pub tenant: Option<String>,
    pub issued_at: i64,
    pub expires_at: i64,
    pub consumed_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

impl StoredToken {
    /// 判断令牌在 `now` 时刻是否处于有效状态（未过期、未撤销、未轮换消耗）。
    pub fn is_active(&self, now: i64) -> bool {
        self.revoked_at.is_none() && self.consumed_at.is_none() && self.expires_at > now
    }
}

/// 用户对客户端的持久化授权同意记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredConsent {
    pub subject: String,
    pub client_id: String,
    pub granted_scopes: Vec<String>,
    pub updated_at: i64,
    pub revoked_at: Option<i64>,
}

/// RFC 8628 设备码状态机。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceCodeStatus {
    Pending,
    Approved,
    Denied,
    Consumed,
}

impl DeviceCodeStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Consumed => "consumed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "approved" => Some(Self::Approved),
            "denied" => Some(Self::Denied),
            "consumed" => Some(Self::Consumed),
            _ => None,
        }
    }
}

/// RFC 8628 设备授权记录（只存 `device_code_hash` 与 `user_code_hash`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredDeviceCode {
    pub device_code_hash: String,
    pub user_code_hash: String,
    pub client_id: String,
    pub scope: String,
    pub status: DeviceCodeStatus,
    pub subject: Option<String>,
    pub sid: Option<String>,
    pub auth_time: Option<i64>,
    pub acr: Option<String>,
    pub amr: Vec<String>,
    pub tenant: Option<String>,
    pub interval_secs: u64,
    pub last_polled_at: Option<i64>,
    pub expires_at: i64,
    pub consumed_at: Option<i64>,
}

/// Back-Channel Logout 投递任务状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogoutDeliveryStatus {
    Pending,
    Delivered,
    Failed,
}

impl LogoutDeliveryStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "delivered" => Some(Self::Delivered),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// 持久化 Back-Channel Logout 1.0 投递与退避重试任务。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogoutDeliveryJob {
    pub jti: String,
    pub client_id: String,
    pub backchannel_logout_uri: String,
    pub subject: String,
    pub sid: Option<String>,
    pub extra_claims: Map<String, Value>,
    pub status: LogoutDeliveryStatus,
    pub attempts: u32,
    pub next_attempt_at: i64,
    pub last_error: Option<String>,
}
