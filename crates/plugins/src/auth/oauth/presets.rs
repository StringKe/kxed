use super::{AppleClientSecretConfig, OAuthProviderConfig, APPLE_ISSUER};
use kxed_core::SecretString;

const GOOGLE_AUTHORIZE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const GOOGLE_JWKS_URI: &str = "https://www.googleapis.com/oauth2/v3/certs";
const GOOGLE_ISSUER: &str = "https://accounts.google.com";
const GOOGLE_LEGACY_ISSUER: &str = "accounts.google.com";

const APPLE_AUTHORIZE_URL: &str = "https://appleid.apple.com/auth/authorize";
const APPLE_TOKEN_URL: &str = "https://appleid.apple.com/auth/token";
const APPLE_JWKS_URI: &str = "https://appleid.apple.com/auth/keys";

const FACEBOOK_AUTHORIZE_URL: &str = "https://www.facebook.com/dialog/oauth";
const FACEBOOK_TOKEN_URL: &str = "https://graph.facebook.com/oauth/access_token";
const FACEBOOK_USERINFO_URL: &str =
    "https://graph.facebook.com/me?fields=id,name,email,picture.type(large)";
const FACEBOOK_ISSUER: &str = "https://www.facebook.com";
const FACEBOOK_JWKS_URI: &str = "https://www.facebook.com/.well-known/oauth/openid/jwks/";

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
            apple_client_secret: None,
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

    /// 构建 Apple Sign In 提供商预设；传入 [`AppleClientSecretConfig`] 时令牌交换自动签发 ES256 `client_secret` JWT。
    pub fn apple(
        client_id: impl Into<String>,
        client_secret: Option<AppleClientSecretConfig>,
        redirect_uri: Option<String>,
    ) -> Self {
        Self {
            provider: "apple".to_owned(),
            client_id: client_id.into(),
            client_secret: None,
            apple_client_secret: client_secret,
            authorize_url: Some(APPLE_AUTHORIZE_URL.to_owned()),
            token_url: Some(APPLE_TOKEN_URL.to_owned()),
            userinfo_url: None,
            jwks_uri: Some(APPLE_JWKS_URI.to_owned()),
            issuer: Some(APPLE_ISSUER.to_owned()),
            additional_issuers: Vec::new(),
            redirect_uri,
            allowed_redirect_origins: Vec::new(),
            allowed_redirect_paths: Vec::new(),
            scopes: vec!["openid".to_owned(), "email".to_owned(), "name".to_owned()],
            use_pkce: true,
        }
    }

    /// 构建 Facebook 提供商预设，同时支持 Graph API `/me` 授权码流与 iOS Facebook Limited Login OIDC 验签。
    pub fn facebook(
        client_id: impl Into<String>,
        client_secret: Option<SecretString>,
        redirect_uri: Option<String>,
    ) -> Self {
        Self {
            provider: "facebook".to_owned(),
            client_id: client_id.into(),
            client_secret,
            apple_client_secret: None,
            authorize_url: Some(FACEBOOK_AUTHORIZE_URL.to_owned()),
            token_url: Some(FACEBOOK_TOKEN_URL.to_owned()),
            userinfo_url: Some(FACEBOOK_USERINFO_URL.to_owned()),
            jwks_uri: Some(FACEBOOK_JWKS_URI.to_owned()),
            issuer: Some(FACEBOOK_ISSUER.to_owned()),
            additional_issuers: Vec::new(),
            redirect_uri,
            allowed_redirect_origins: Vec::new(),
            allowed_redirect_paths: Vec::new(),
            scopes: vec!["public_profile".to_owned(), "email".to_owned()],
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
            apple_client_secret: None,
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
            apple_client_secret: None,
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
}
