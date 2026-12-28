mod validate;

pub(crate) use validate::validate_endpoint_uri;

use super::SigningAlgorithm;
use kxed_core::{ConfigError, ConfigSection, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

pub const DEFAULT_PATH_PREFIX: &str = "/oauth2";
pub const DEFAULT_CODE_LIFETIME: Duration = Duration::from_secs(60);
pub const DEFAULT_ACCESS_TOKEN_LIFETIME: Duration = Duration::from_secs(300);
pub const DEFAULT_REFRESH_TOKEN_LIFETIME: Duration = Duration::from_secs(7 * 86_400);
pub const DEFAULT_ID_TOKEN_LIFETIME: Duration = Duration::from_secs(300);
pub const DEFAULT_DEVICE_CODE_LIFETIME: Duration = Duration::from_secs(600);
pub const DEFAULT_DEVICE_POLL_INTERVAL: Duration = Duration::from_secs(5);
pub const DEFAULT_LOGOUT_TOKEN_LIFETIME: Duration = Duration::from_secs(120);
pub const DEFAULT_CLOCK_SKEW: Duration = Duration::from_secs(60);

/// OAuth 2.1 / OIDC 服务端持久化后端类型（支持四基准后端：`memory`、`sql`/`database`、`redis`、`valkey`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthProviderBackendKind {
    #[default]
    Memory,
    #[serde(alias = "valkey")]
    Redis,
    #[serde(alias = "sql")]
    Database,
}

/// Access Token 签发格式（两种格式均落库摘要并支持 RFC 7009 撤销与 RFC 7662 内省）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessTokenFormat {
    #[default]
    Jwt,
    Opaque,
}

/// 单把签名私钥配置（支持 `private_key_pem` 原始 PEM / `_FILE` 或 `private_key_pem_b64` Base64 编码 PEM，不落库、不打日志）。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct SigningKeyConfig {
    #[serde(default)]
    pub kid: Option<String>,
    #[serde(default)]
    pub algorithm: SigningAlgorithm,
    #[serde(default)]
    pub private_key_pem: Option<SecretString>,
    #[serde(default)]
    pub private_key_pem_b64: Option<SecretString>,
}

impl std::fmt::Debug for SigningKeyConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningKeyConfig")
            .field("kid", &self.kid)
            .field("algorithm", &self.algorithm)
            .finish_non_exhaustive()
    }
}

/// 静态登记客户端配置（适合第一方内部应用）。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct StaticClientConfig {
    pub client_id: String,
    #[serde(default)]
    pub client_name: Option<String>,
    #[serde(default)]
    pub client_secret: Option<SecretString>,
    /// 从指定环境变量名读取机密客户端密钥（适合在配置文件声明静态客户端、由外部密文管理注入独立密钥变量）。
    #[serde(default)]
    pub client_secret_env: Option<String>,
    #[serde(default)]
    pub redirect_uris: Vec<String>,
    #[serde(default)]
    pub post_logout_redirect_uris: Vec<String>,
    #[serde(default)]
    pub backchannel_logout_uri: Option<String>,
    #[serde(default = "default_grant_types")]
    pub grant_types: Vec<String>,
    #[serde(default = "default_response_types")]
    pub response_types: Vec<String>,
    #[serde(default = "default_allowed_scopes")]
    pub allowed_scopes: Vec<String>,
    #[serde(default)]
    pub skip_consent: bool,
    #[serde(default)]
    pub access_token_format: Option<AccessTokenFormat>,
    #[serde(default)]
    pub audiences: Vec<String>,
}

impl std::fmt::Debug for StaticClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaticClientConfig")
            .field("client_id", &self.client_id)
            .field("client_name", &self.client_name)
            .field("skip_consent", &self.skip_consent)
            .finish_non_exhaustive()
    }
}

/// RFC 7591 动态客户端注册配置（默认关闭）。
#[derive(Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct DynamicRegistrationConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub initial_access_token: Option<SecretString>,
    #[serde(default = "default_allowed_scopes")]
    pub allowed_scopes: Vec<String>,
    #[serde(default = "default_dynamic_grants")]
    pub allowed_grant_types: Vec<String>,
}

impl std::fmt::Debug for DynamicRegistrationConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicRegistrationConfig")
            .field("enabled", &self.enabled)
            .field("has_initial_token", &self.initial_access_token.is_some())
            .finish()
    }
}

/// RFC 9728 受保护资源元数据配置（可选开启 `/.well-known/oauth-protected-resource`）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ProtectedResourceConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub resource: String,
    #[serde(default)]
    pub scopes_supported: Vec<String>,
    #[serde(default)]
    pub resource_documentation: Option<String>,
}

/// `[oauth_provider]` 强类型配置段；默认 `enabled = false` 保持零开销、零路由。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct OAuthProviderConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub backend: OAuthProviderBackendKind,
    #[serde(default)]
    pub redis_key_prefix: Option<String>,
    #[serde(default)]
    pub issuer: String,
    #[serde(default = "default_path_prefix")]
    pub path_prefix: String,
    /// 可选：撤销状态查询端点（Back-Channel 登出的回退途径）的额外兼容路径（例如 `"/api/internal/oidc/revocation-status"`）；标准路径 `{path_prefix}/revocation-status` 始终可用。
    #[serde(default)]
    pub revocation_status_path: Option<String>,
    #[serde(default)]
    pub allow_insecure_http: bool,
    #[serde(default)]
    pub access_token_format: AccessTokenFormat,
    #[serde(default)]
    pub signing_key: Option<SigningKeyConfig>,
    #[serde(default)]
    pub previous_signing_keys: Vec<SigningKeyConfig>,
    #[serde(default = "default_code_lifetime", with = "kxed_duration")]
    pub code_lifetime: Duration,
    #[serde(default = "default_access_token_lifetime", with = "kxed_duration")]
    pub access_token_lifetime: Duration,
    #[serde(default = "default_refresh_token_lifetime", with = "kxed_duration")]
    pub refresh_token_lifetime: Duration,
    #[serde(default = "default_id_token_lifetime", with = "kxed_duration")]
    pub id_token_lifetime: Duration,
    #[serde(default = "default_device_code_lifetime", with = "kxed_duration")]
    pub device_code_lifetime: Duration,
    #[serde(default = "default_device_poll_interval", with = "kxed_duration")]
    pub device_poll_interval: Duration,
    #[serde(default = "default_logout_token_lifetime", with = "kxed_duration")]
    pub logout_token_lifetime: Duration,
    #[serde(default = "default_clock_skew", with = "kxed_duration")]
    pub clock_skew: Duration,
    #[serde(default = "default_supported_scopes")]
    pub scopes_supported: Vec<String>,
    #[serde(default)]
    pub clients: Vec<StaticClientConfig>,
    #[serde(default)]
    pub dynamic_registration: DynamicRegistrationConfig,
    #[serde(default)]
    pub protected_resource: ProtectedResourceConfig,
}

impl std::fmt::Debug for OAuthProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthProviderConfig")
            .field("enabled", &self.enabled)
            .field("backend", &self.backend)
            .field("issuer", &self.issuer)
            .field("path_prefix", &self.path_prefix)
            .field("access_token_format", &self.access_token_format)
            .finish_non_exhaustive()
    }
}

impl Default for OAuthProviderConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            backend: OAuthProviderBackendKind::Memory,
            redis_key_prefix: None,
            issuer: String::new(),
            path_prefix: DEFAULT_PATH_PREFIX.to_owned(),
            revocation_status_path: None,
            allow_insecure_http: false,
            access_token_format: AccessTokenFormat::Jwt,
            signing_key: None,
            previous_signing_keys: Vec::new(),
            code_lifetime: DEFAULT_CODE_LIFETIME,
            access_token_lifetime: DEFAULT_ACCESS_TOKEN_LIFETIME,
            refresh_token_lifetime: DEFAULT_REFRESH_TOKEN_LIFETIME,
            id_token_lifetime: DEFAULT_ID_TOKEN_LIFETIME,
            device_code_lifetime: DEFAULT_DEVICE_CODE_LIFETIME,
            device_poll_interval: DEFAULT_DEVICE_POLL_INTERVAL,
            logout_token_lifetime: DEFAULT_LOGOUT_TOKEN_LIFETIME,
            clock_skew: DEFAULT_CLOCK_SKEW,
            scopes_supported: default_supported_scopes(),
            clients: Vec::new(),
            dynamic_registration: DynamicRegistrationConfig::default(),
            protected_resource: ProtectedResourceConfig::default(),
        }
    }
}

kxed_core::config_section!(
    OAuthProviderConfig,
    owners = [crate::auth::provider::OAuthProviderPlugin],
    secret_keys = [
        "signing_key",
        "previous_signing_keys",
        "clients",
        "dynamic_registration.initial_access_token"
    ]
);

impl ConfigSection for OAuthProviderConfig {
    const NAMESPACE: &'static str = "oauth_provider";

    fn defaults() -> Value {
        json!({
            "enabled": false,
            "backend": "memory",
            "redis_key_prefix": null,
            "issuer": "",
            "path_prefix": DEFAULT_PATH_PREFIX,
            "revocation_status_path": null,
            "allow_insecure_http": false,
            "access_token_format": "jwt",
            "signing_key": null,
            "previous_signing_keys": [],
            "code_lifetime": "60s",
            "access_token_lifetime": "5m",
            "refresh_token_lifetime": "7d",
            "id_token_lifetime": "5m",
            "device_code_lifetime": "10m",
            "device_poll_interval": "5s",
            "logout_token_lifetime": "2m",
            "clock_skew": "60s",
            "scopes_supported": ["openid", "profile", "email", "phone", "offline_access"],
            "clients": [],
            "dynamic_registration": {
                "enabled": false,
                "initial_access_token": null,
                "allowed_scopes": ["openid", "profile", "email"],
                "allowed_grant_types": ["authorization_code", "refresh_token"]
            },
            "protected_resource": {
                "enabled": false,
                "resource": "",
                "scopes_supported": [],
                "resource_documentation": null
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate::validate_provider_config(self)
    }
}

fn default_path_prefix() -> String {
    DEFAULT_PATH_PREFIX.to_owned()
}
fn default_code_lifetime() -> Duration {
    DEFAULT_CODE_LIFETIME
}
fn default_access_token_lifetime() -> Duration {
    DEFAULT_ACCESS_TOKEN_LIFETIME
}
fn default_refresh_token_lifetime() -> Duration {
    DEFAULT_REFRESH_TOKEN_LIFETIME
}
fn default_id_token_lifetime() -> Duration {
    DEFAULT_ID_TOKEN_LIFETIME
}
fn default_device_code_lifetime() -> Duration {
    DEFAULT_DEVICE_CODE_LIFETIME
}
fn default_device_poll_interval() -> Duration {
    DEFAULT_DEVICE_POLL_INTERVAL
}
fn default_logout_token_lifetime() -> Duration {
    DEFAULT_LOGOUT_TOKEN_LIFETIME
}
fn default_clock_skew() -> Duration {
    DEFAULT_CLOCK_SKEW
}
fn default_grant_types() -> Vec<String> {
    vec!["authorization_code".to_owned()]
}
fn default_dynamic_grants() -> Vec<String> {
    vec!["authorization_code".to_owned(), "refresh_token".to_owned()]
}
fn default_response_types() -> Vec<String> {
    vec!["code".to_owned()]
}
fn default_allowed_scopes() -> Vec<String> {
    vec![
        "openid".to_owned(),
        "profile".to_owned(),
        "email".to_owned(),
    ]
}
fn default_supported_scopes() -> Vec<String> {
    vec![
        "openid".to_owned(),
        "profile".to_owned(),
        "email".to_owned(),
        "phone".to_owned(),
        "offline_access".to_owned(),
    ]
}
