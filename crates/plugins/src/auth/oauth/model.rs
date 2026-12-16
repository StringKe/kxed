use kxed_core::SecretString;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// 允许暂存态 `created_at` 相对当前时钟略微超前的容忍秒数。
const STATE_FUTURE_SKEW_SECS: i64 = 60;

/// 发起单次 OAuth2 / OIDC 授权时的按次覆盖选项。
#[derive(Clone, Debug, Default)]
pub struct OAuthAuthorizationOptions {
    /// 覆盖提供商配置的默认 scope 列表。
    pub scopes: Option<Vec<String>>,
    /// 附加查询参数（如 `prompt=consent`、`access_type=offline`），禁止覆盖安全保留参数。
    pub extra_query: Vec<(String, String)>,
    /// 覆盖本次授权暂存态的有效期。
    pub state_lifetime: Option<Duration>,
    /// 显式控制是否生成 `nonce`；未指定时在请求包含 `openid` scope 时自动生成。
    pub include_nonce: Option<bool>,
    /// 按次覆盖回调 URI；缺省时回退到 `OAuthProviderConfig::redirect_uri`。
    pub redirect_uri: Option<String>,
}

impl OAuthAuthorizationOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_scopes<I, S>(mut self, scopes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.scopes = Some(scopes.into_iter().map(Into::into).collect());
        self
    }

    pub fn with_extra_query(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_query.push((key.into(), value.into()));
        self
    }

    pub fn with_state_lifetime(mut self, lifetime: Duration) -> Self {
        self.state_lifetime = Some(lifetime);
        self
    }

    pub fn with_nonce(mut self, enabled: bool) -> Self {
        self.include_nonce = Some(enabled);
        self
    }

    pub fn with_redirect_uri(mut self, uri: impl Into<String>) -> Self {
        self.redirect_uri = Some(uri.into());
        self
    }
}

/// 授权发起结果：包含需要重定向给浏览器的完整 URL 以及须单次暂存在会话或缓存中的状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthAuthorizationStart {
    pub authorization_url: String,
    pub pending: OAuthPendingState,
}

/// 跨重定向暂存的防重放与 PKCE 校验上下文；回调校验时必须按单次消费语义取出并销毁。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthPendingState {
    pub provider: String,
    pub state: String,
    pub nonce: Option<String>,
    pub code_verifier: Option<String>,
    pub redirect_uri: String,
    pub created_at: i64,
    pub expires_at: i64,
}

impl OAuthPendingState {
    /// 判定暂存授权态在 `now_unix`（Unix 秒）时刻是否已过期或时间戳异常。
    pub fn is_expired(&self, now_unix: i64) -> bool {
        self.expires_at <= self.created_at
            || now_unix >= self.expires_at
            || now_unix < self.created_at.saturating_sub(STATE_FUTURE_SKEW_SECS)
    }
}

/// 令牌端点返回的访问令牌、刷新令牌与可选 OIDC ID Token；敏感值以 `SecretString` 持有并自动脱敏。
#[derive(Clone, Debug)]
pub struct OAuthTokenResponse {
    pub access_token: SecretString,
    pub token_type: String,
    pub expires_in: Option<u64>,
    pub refresh_token: Option<SecretString>,
    pub id_token: Option<SecretString>,
    pub scope: Option<String>,
}

/// OIDC Discovery（`/.well-known/openid-configuration`）文档摘要。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcDiscoveryDocument {
    pub issuer: String,
    pub authorization_endpoint: Option<String>,
    pub token_endpoint: Option<String>,
    pub userinfo_endpoint: Option<String>,
    pub jwks_uri: String,
    #[serde(default)]
    pub id_token_signing_alg_values_supported: Vec<String>,
}

/// 经签名、签发方、受众、有效期与可选 `nonce` 校验通过的 OIDC ID Token 声明。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcClaims {
    pub issuer: String,
    pub subject: String,
    pub audiences: Vec<String>,
    pub authorized_party: Option<String>,
    pub expires_at: i64,
    pub issued_at: Option<i64>,
    pub not_before: Option<i64>,
    pub nonce: Option<String>,
    pub email: Option<String>,
    pub email_verified: bool,
    pub name: Option<String>,
    pub given_name: Option<String>,
    pub family_name: Option<String>,
    pub picture: Option<String>,
    pub locale: Option<String>,
    pub raw: Value,
}

impl OidcClaims {
    /// 解析 Apple Sign In 等提供商的 `is_private_email` 声明，兼容布尔与 `"true"` / `"false"` 字符串。
    pub fn is_private_email(&self) -> Option<bool> {
        super::oidc::parse_bool_claim(self.raw.get("is_private_email"))
    }

    /// 转换为统一的外部身份画像，供自动关联判定与身份绑定持久化复用。
    pub fn to_identity_profile(&self, provider: impl Into<String>) -> OAuthIdentityProfile {
        OAuthIdentityProfile {
            provider: provider.into(),
            external_sub: self.subject.clone(),
            email: self.email.clone(),
            email_verified: self.email_verified,
            display_name: self.name.clone(),
            username: self
                .raw
                .get("preferred_username")
                .and_then(Value::as_str)
                .map(str::to_owned),
            avatar_url: self.picture.clone(),
            raw: self.raw.clone(),
        }
    }

    pub fn into_identity_profile(self, provider: impl Into<String>) -> OAuthIdentityProfile {
        let username = self
            .raw
            .get("preferred_username")
            .and_then(Value::as_str)
            .map(str::to_owned);
        OAuthIdentityProfile {
            provider: provider.into(),
            external_sub: self.subject,
            email: self.email,
            email_verified: self.email_verified,
            display_name: self.name,
            username,
            avatar_url: self.picture,
            raw: self.raw,
        }
    }
}

/// 纯 OAuth2 UserInfo 端点返回的用户画像。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthUserInfo {
    pub subject: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub name: Option<String>,
    pub username: Option<String>,
    pub picture: Option<String>,
    pub raw: Value,
}

impl OAuthUserInfo {
    pub fn to_identity_profile(&self, provider: impl Into<String>) -> OAuthIdentityProfile {
        OAuthIdentityProfile {
            provider: provider.into(),
            external_sub: self.subject.clone(),
            email: self.email.clone(),
            email_verified: self.email_verified,
            display_name: self.name.clone(),
            username: self.username.clone(),
            avatar_url: self.picture.clone(),
            raw: self.raw.clone(),
        }
    }

    pub fn into_identity_profile(self, provider: impl Into<String>) -> OAuthIdentityProfile {
        OAuthIdentityProfile {
            provider: provider.into(),
            external_sub: self.subject,
            email: self.email,
            email_verified: self.email_verified,
            display_name: self.name,
            username: self.username,
            avatar_url: self.picture,
            raw: self.raw,
        }
    }
}

/// OIDC ID Token、OAuth2 UserInfo 与 Telegram Login Widget 收敛后的统一外部身份画像。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthIdentityProfile {
    pub provider: String,
    pub external_sub: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub display_name: Option<String>,
    pub username: Option<String>,
    pub avatar_url: Option<String>,
    pub raw: Value,
}

/// 本地主体与第三方外部身份的一条持久化绑定记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthIdentityLink {
    pub subject: String,
    pub provider: String,
    pub external_sub: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub profile: Value,
    pub linked_at: i64,
}

impl OAuthIdentityLink {
    /// 从已验证的外部身份画像构造绑定记录。
    pub fn from_profile(
        subject: impl Into<String>,
        profile: &OAuthIdentityProfile,
        linked_at: i64,
    ) -> Self {
        Self {
            subject: subject.into(),
            provider: profile.provider.clone(),
            external_sub: profile.external_sub.clone(),
            email: profile.email.clone(),
            email_verified: profile.email_verified,
            profile: profile.raw.clone(),
            linked_at,
        }
    }
}
