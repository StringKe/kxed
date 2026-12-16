pub(crate) use super::redirect::validate_http_url;
use super::OAuthError;
use kxed_core::SecretString;
use std::time::Duration;
use url::Url;

/// 默认 OAuth2 / OIDC 授权暂存态有效期（10 分钟）。
pub const DEFAULT_STATE_LIFETIME: Duration = Duration::from_secs(600);
/// 默认 JWKS 缓存 TTL（1 小时）。
pub const DEFAULT_JWKS_TTL: Duration = Duration::from_secs(3600);
/// 默认 JWKS 因 `kid` 未命中触发强制刷新的最小间隔，防止恶意随机 `kid` 击穿上游。
pub const DEFAULT_JWKS_MIN_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
/// 默认 OIDC Discovery 文档缓存 TTL（1 小时）。
pub const DEFAULT_DISCOVERY_TTL: Duration = Duration::from_secs(3600);
/// 默认 ID Token 时间声明容忍偏移（60 秒）。
pub const DEFAULT_CLOCK_SKEW: Duration = Duration::from_secs(60);

const GOOGLE_AUTHORIZE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const GOOGLE_JWKS_URI: &str = "https://www.googleapis.com/oauth2/v3/certs";
const GOOGLE_ISSUER: &str = "https://accounts.google.com";
const GOOGLE_LEGACY_ISSUER: &str = "accounts.google.com";

/// OAuth2 / OIDC 身份提供商配置。
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct OAuthProviderConfig {
    /// 提供商唯一短名（如 `"google"`、`"github"`、`"apple"`），用作外部身份关联的命名空间。
    pub provider: String,
    /// 提供商分配的客户端标识。
    pub client_id: String,
    /// 服务端机密客户端密钥；原生移动端 PKCE 公共客户端或纯 ID Token 验签场景可为空。
    pub client_secret: Option<SecretString>,
    /// 授权跳转端点 URL；配置了 `issuer` 时也可经 OIDC Discovery 自动补齐。
    pub authorize_url: Option<String>,
    /// 令牌交换端点 URL；配置了 `issuer` 时也可经 OIDC Discovery 自动补齐。
    pub token_url: Option<String>,
    /// 纯 OAuth2 或补充资料拉取使用的 UserInfo 端点 URL。
    pub userinfo_url: Option<String>,
    /// JWKS 公钥集端点 URL；为空且配置了 `issuer` 时按 OIDC Discovery 自动解析。
    pub jwks_uri: Option<String>,
    /// OIDC 签发方标识（`iss`），同时作为 Discovery 的根地址。
    pub issuer: Option<String>,
    /// 额外接受的 `iss` 值（如 Google 历史兼容的 `"accounts.google.com"`）。
    pub additional_issuers: Vec<String>,
    /// 授权码回调 URI；仅做移动端 ID Token 直换验签或全量按次覆盖时可为空。
    pub redirect_uri: Option<String>,
    /// 允许的回调 origin 白名单（如 `"https://app.example.com"`）；非空时强制校验回调 URI 的 origin 命中白名单。
    pub allowed_redirect_origins: Vec<String>,
    /// 允许的回调路径白名单（如 `"/auth/google/callback"`）；非空时强制校验回调 URI 路径精确命中白名单。
    pub allowed_redirect_paths: Vec<String>,
    /// 默认请求的 OAuth2 / OIDC scope 列表。
    pub scopes: Vec<String>,
    /// 是否默认启用 PKCE S256（默认 `true`）。
    pub use_pkce: bool,
}

impl OAuthProviderConfig {
    /// 构建 Google OAuth2 / OIDC 提供商预设，开箱支持 Web 授权码流与移动端 Google Sign-In ID Token 直换。
    pub fn google(
        client_id: impl Into<String>,
        client_secret: Option<SecretString>,
        redirect_uri: Option<String>,
    ) -> Self {
        Self {
            provider: "google".to_owned(),
            client_id: client_id.into(),
            client_secret,
            authorize_url: Some(GOOGLE_AUTHORIZE_URL.to_owned()),
            token_url: Some(GOOGLE_TOKEN_URL.to_owned()),
            userinfo_url: Some(GOOGLE_USERINFO_URL.to_owned()),
            jwks_uri: Some(GOOGLE_JWKS_URI.to_owned()),
            issuer: Some(GOOGLE_ISSUER.to_owned()),
            additional_issuers: vec![GOOGLE_LEGACY_ISSUER.to_owned()],
            redirect_uri,
            allowed_redirect_origins: Vec::new(),
            allowed_redirect_paths: Vec::new(),
            scopes: vec![
                "openid".to_owned(),
                "email".to_owned(),
                "profile".to_owned(),
            ],
            use_pkce: true,
        }
    }

    /// 构建标准 OIDC 提供商配置，默认启用 PKCE S256 并请求 `openid email profile`；端点可手动指定或交由 Discovery 补齐。
    pub fn oidc(
        provider: impl Into<String>,
        issuer: impl Into<String>,
        client_id: impl Into<String>,
        client_secret: Option<SecretString>,
        redirect_uri: Option<String>,
    ) -> Self {
        Self {
            provider: provider.into(),
            client_id: client_id.into(),
            client_secret,
            authorize_url: None,
            token_url: None,
            userinfo_url: None,
            jwks_uri: None,
            issuer: Some(issuer.into()),
            additional_issuers: Vec::new(),
            redirect_uri,
            allowed_redirect_origins: Vec::new(),
            allowed_redirect_paths: Vec::new(),
            scopes: vec![
                "openid".to_owned(),
                "email".to_owned(),
                "profile".to_owned(),
            ],
            use_pkce: true,
        }
    }

    /// 构建通用 OAuth2 授权码流提供商配置，默认启用 PKCE S256。
    pub fn oauth2(
        provider: impl Into<String>,
        client_id: impl Into<String>,
        client_secret: Option<SecretString>,
        authorize_url: impl Into<String>,
        token_url: impl Into<String>,
        redirect_uri: impl Into<String>,
    ) -> Self {
        Self {
            provider: provider.into(),
            client_id: client_id.into(),
            client_secret,
            authorize_url: Some(authorize_url.into()),
            token_url: Some(token_url.into()),
            userinfo_url: None,
            jwks_uri: None,
            issuer: None,
            additional_issuers: Vec::new(),
            redirect_uri: Some(redirect_uri.into()),
            allowed_redirect_origins: Vec::new(),
            allowed_redirect_paths: Vec::new(),
            scopes: Vec::new(),
            use_pkce: true,
        }
    }

    pub fn with_client_secret(mut self, secret: SecretString) -> Self {
        self.client_secret = Some(secret);
        self
    }

    pub fn with_authorize_url(mut self, url: impl Into<String>) -> Self {
        self.authorize_url = Some(url.into());
        self
    }

    pub fn with_token_url(mut self, url: impl Into<String>) -> Self {
        self.token_url = Some(url.into());
        self
    }

    pub fn with_userinfo_url(mut self, url: impl Into<String>) -> Self {
        self.userinfo_url = Some(url.into());
        self
    }

    pub fn with_jwks_uri(mut self, url: impl Into<String>) -> Self {
        self.jwks_uri = Some(url.into());
        self
    }

    pub fn with_issuer(mut self, issuer: impl Into<String>) -> Self {
        self.issuer = Some(issuer.into());
        self
    }

    pub fn with_additional_issuer(mut self, issuer: impl Into<String>) -> Self {
        self.additional_issuers.push(issuer.into());
        self
    }

    pub fn with_redirect_uri(mut self, uri: impl Into<String>) -> Self {
        self.redirect_uri = Some(uri.into());
        self
    }

    pub fn with_allowed_redirect_origin(mut self, origin: impl Into<String>) -> Self {
        self.allowed_redirect_origins.push(origin.into());
        self
    }

    pub fn with_allowed_redirect_origins<I, S>(mut self, origins: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.allowed_redirect_origins = origins.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_allowed_redirect_path(mut self, path: impl Into<String>) -> Self {
        self.allowed_redirect_paths.push(path.into());
        self
    }

    pub fn with_allowed_redirect_paths<I, S>(mut self, paths: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.allowed_redirect_paths = paths.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_scopes<I, S>(mut self, scopes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.scopes = scopes.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_pkce(mut self, enabled: bool) -> Self {
        self.use_pkce = enabled;
        self
    }

    pub(crate) fn check_provider_identity(&self) -> Result<(), OAuthError> {
        let provider = self.provider.trim();
        if provider.is_empty() || provider.len() > 64 {
            return Err(OAuthError::invalid_config(
                "provider name must be 1..=64 non-empty characters",
            ));
        }
        if self.client_id.trim().is_empty() {
            return Err(OAuthError::invalid_config("client_id must not be empty"));
        }
        Ok(())
    }

    pub(crate) fn accepted_issuers(&self) -> Result<Vec<&str>, OAuthError> {
        let primary = self
            .issuer
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                OAuthError::invalid_config("issuer is required for OIDC verification")
            })?;
        let mut issuers = Vec::with_capacity(1 + self.additional_issuers.len());
        issuers.push(primary);
        for extra in &self.additional_issuers {
            let trimmed = extra.trim();
            if !trimmed.is_empty() && !issuers.contains(&trimmed) {
                issuers.push(trimmed);
            }
        }
        Ok(issuers)
    }

    pub(crate) fn require_http_url<'a>(
        &'a self,
        label: &'static str,
        value: Option<&'a str>,
        allow_insecure_http: bool,
    ) -> Result<Url, OAuthError> {
        let raw = value
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| OAuthError::invalid_config(format!("{label} is required")))?;
        validate_http_url(label, raw, allow_insecure_http)
    }
}

/// [`OAuthClient`](super::OAuthClient) 的运行期行为配置（缓存 TTL、限频窗口与时钟偏移）。
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct OAuthClientConfig {
    /// 授权暂存态默认有效期。
    pub state_lifetime: Duration,
    /// JWKS 缓存有效期。
    pub jwks_ttl: Duration,
    /// `kid` 未命中触发强制刷新的最小冷却间隔。
    pub jwks_min_refresh_interval: Duration,
    /// OIDC Discovery 文档缓存有效期。
    pub discovery_ttl: Duration,
    /// ID Token `exp` / `nbf` 校验允许的时钟偏移。
    pub clock_skew: Duration,
    /// 是否允许出站请求访问内网/回环地址（默认 `false`，强制启用 `only_public_targets()` 防 SSRF；仅内网 IdP 或本地 mock 测试可显式开启）。
    pub allow_private_targets: bool,
    /// 是否允许 OAuth/OIDC 端点使用明文 `http://`（默认 `false`，生产强制要求 `https://`；仅本地 mock OIDC 测试可显式开启）。
    pub allow_insecure_http: bool,
}

impl Default for OAuthClientConfig {
    fn default() -> Self {
        Self {
            state_lifetime: DEFAULT_STATE_LIFETIME,
            jwks_ttl: DEFAULT_JWKS_TTL,
            jwks_min_refresh_interval: DEFAULT_JWKS_MIN_REFRESH_INTERVAL,
            discovery_ttl: DEFAULT_DISCOVERY_TTL,
            clock_skew: DEFAULT_CLOCK_SKEW,
            allow_private_targets: false,
            allow_insecure_http: false,
        }
    }
}

impl OAuthClientConfig {
    pub fn with_state_lifetime(mut self, lifetime: Duration) -> Self {
        self.state_lifetime = lifetime;
        self
    }

    pub fn with_jwks_ttl(mut self, ttl: Duration) -> Self {
        self.jwks_ttl = ttl;
        self
    }

    pub fn with_jwks_min_refresh_interval(mut self, interval: Duration) -> Self {
        self.jwks_min_refresh_interval = interval;
        self
    }

    pub fn with_discovery_ttl(mut self, ttl: Duration) -> Self {
        self.discovery_ttl = ttl;
        self
    }

    pub fn with_clock_skew(mut self, skew: Duration) -> Self {
        self.clock_skew = skew;
        self
    }

    pub fn with_allow_private_targets(mut self, allow: bool) -> Self {
        self.allow_private_targets = allow;
        self
    }

    pub fn with_allow_insecure_http(mut self, allow: bool) -> Self {
        self.allow_insecure_http = allow;
        self
    }
}
