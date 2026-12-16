use crate::auth::provider::{OAuthErrorCode, OAuthProviderError};

/// 资源服务器侧令牌验证配置（支持离线 JWKS 验签与 Opaque/实时内省）。
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct OAuthResourceConfig {
    pub issuer: String,
    pub audience: String,
    pub required_scopes: Vec<String>,
    pub clock_skew_secs: u64,
    pub resource_metadata_url: Option<String>,
    pub jwks_uri: Option<String>,
    pub allow_opaque_store_lookup: bool,
}

impl OAuthResourceConfig {
    /// 构造绑定特定 `issuer` 与 `audience` 的资源服务器校验配置。
    pub fn new(issuer: impl Into<String>, audience: impl Into<String>) -> Self {
        Self {
            issuer: issuer.into(),
            audience: audience.into(),
            required_scopes: Vec::new(),
            clock_skew_secs: 60,
            resource_metadata_url: None,
            jwks_uri: None,
            allow_opaque_store_lookup: true,
        }
    }

    /// 要求访问令牌必须包含全部指定 scope。
    #[must_use]
    pub fn with_required_scopes(mut self, scopes: Vec<String>) -> Self {
        self.required_scopes = scopes;
        self
    }

    /// 指定 RFC 9728 受保护资源元数据 URL，鉴权失败时写入 `WWW-Authenticate` 头。
    #[must_use]
    pub fn with_resource_metadata_url(mut self, url: impl Into<String>) -> Self {
        self.resource_metadata_url = Some(url.into());
        self
    }

    /// 指定远程 JWKS 地址（跨进程资源服务器使用）。
    #[must_use]
    pub fn with_jwks_uri(mut self, uri: impl Into<String>) -> Self {
        self.jwks_uri = Some(uri.into());
        self
    }
}

/// 通过资源服务器校验后的已认证访问令牌信息（可经 [`super::OAuthBearer`] Extractor 注入任意 Axum Handler）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedAccessToken {
    pub subject: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub audiences: Vec<String>,
    pub jti: Option<String>,
    pub tenant: Option<String>,
    pub exp: i64,
}

impl VerifiedAccessToken {
    /// 检查令牌是否包含指定单个 scope。
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|item| item == scope)
    }

    /// 校验令牌是否包含全部必需 scope，缺失返回 403 `insufficient_scope`。
    pub fn require_scopes(&self, required: &[&str]) -> Result<(), OAuthProviderError> {
        for scope in required {
            if !self.has_scope(scope) {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InsufficientScope,
                    format!("missing required scope `{scope}`"),
                ));
            }
        }
        Ok(())
    }
}
