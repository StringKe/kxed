use serde::{Deserialize, Serialize};

/// OIDC Discovery 1.0 与 RFC 8414 授权服务器元数据文档。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthorizationServerMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub userinfo_endpoint: String,
    pub jwks_uri: String,
    pub revocation_endpoint: String,
    pub introspection_endpoint: String,
    pub end_session_endpoint: String,
    pub device_authorization_endpoint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registration_endpoint: Option<String>,
    pub response_types_supported: Vec<String>,
    pub grant_types_supported: Vec<String>,
    pub subject_types_supported: Vec<String>,
    pub id_token_signing_alg_values_supported: Vec<String>,
    pub scopes_supported: Vec<String>,
    pub token_endpoint_auth_methods_supported: Vec<String>,
    pub code_challenge_methods_supported: Vec<String>,
    pub claims_supported: Vec<String>,
    pub backchannel_logout_supported: bool,
    pub backchannel_logout_session_supported: bool,
}

/// RFC 9728 受保护资源元数据文档的标准发现路径。
pub const PROTECTED_RESOURCE_METADATA_PATH: &str = "/.well-known/oauth-protected-resource";

/// RFC 9728 受保护资源元数据文档（`/.well-known/oauth-protected-resource`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectedResourceMetadata {
    pub resource: String,
    pub authorization_servers: Vec<String>,
    pub bearer_methods_supported: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub scopes_supported: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_documentation: Option<String>,
}

impl ProtectedResourceMetadata {
    /// 构造标准 RFC 9728 受保护资源元数据（默认仅允许 `Authorization: Bearer` 头部传票）。
    pub fn new(
        resource: impl Into<String>,
        authorization_servers: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            resource: resource.into(),
            authorization_servers: authorization_servers
                .into_iter()
                .map(|server| server.into().trim_end_matches('/').to_owned())
                .filter(|server| !server.is_empty())
                .collect(),
            bearer_methods_supported: vec!["header".to_owned()],
            scopes_supported: Vec::new(),
            resource_documentation: None,
        }
    }

    /// 设置资源服务器声明支持的 OAuth scope 列表。
    #[must_use]
    pub fn with_scopes_supported(
        mut self,
        scopes: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.scopes_supported = scopes.into_iter().map(Into::into).collect();
        self
    }

    /// 覆写支持的 Bearer 令牌传递方式（RFC 9728 默认 `["header"]`）。
    #[must_use]
    pub fn with_bearer_methods_supported(
        mut self,
        methods: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.bearer_methods_supported = methods.into_iter().map(Into::into).collect();
        self
    }

    /// 设置受保护资源的说明文档 URL。
    #[must_use]
    pub fn with_resource_documentation(mut self, url: impl Into<String>) -> Self {
        self.resource_documentation = Some(url.into());
        self
    }

    /// 基于资源服务器基础地址（如 `https://api.example.com`）拼出标准 RFC 9728 发现地址。
    pub fn well_known_uri(base_origin: &str) -> String {
        format!(
            "{}{}",
            base_origin.trim_end_matches('/'),
            PROTECTED_RESOURCE_METADATA_PATH
        )
    }

    /// 渲染为带公共缓存头的 RFC 9728 JSON HTTP 响应。
    pub fn to_http_response(&self) -> kxed_core::http::Response {
        use kxed_core::http::extract::Json;
        use kxed_core::http::header::CACHE_CONTROL;
        use kxed_core::http::response::IntoResponse;
        use kxed_core::http::{HeaderValue, StatusCode};

        let mut resp = (StatusCode::OK, Json(self)).into_response();
        resp.headers_mut().insert(
            CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=300"),
        );
        resp
    }
}

/// 为独立资源服务器（如独立 MCP / API 服务）生成 RFC 9728 `GET /.well-known/oauth-protected-resource` 路由。
pub fn protected_resource_metadata_router(
    metadata: ProtectedResourceMetadata,
) -> kxed_core::http::Router {
    let shared = std::sync::Arc::new(metadata);
    kxed_core::http::Router::new().route(
        PROTECTED_RESOURCE_METADATA_PATH,
        kxed_core::http::get(move || {
            let meta = std::sync::Arc::clone(&shared);
            async move { meta.to_http_response() }
        }),
    )
}

/// `/oauth2/token` 成功响应载荷。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TokenIssueResponse {
    pub access_token: String,
    pub token_type: String,
    pub expires_in: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
}

/// RFC 7662 令牌内省响应载荷。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct IntrospectionResponse {
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exp: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iat: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aud: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iss: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jti: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tid: Option<String>,
}

/// RFC 7591 动态客户端注册请求。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DynamicClientRegistrationRequest {
    #[serde(default)]
    pub client_name: Option<String>,
    #[serde(default)]
    pub redirect_uris: Vec<String>,
    #[serde(default)]
    pub post_logout_redirect_uris: Vec<String>,
    #[serde(default)]
    pub grant_types: Vec<String>,
    #[serde(default)]
    pub response_types: Vec<String>,
    #[serde(default)]
    pub token_endpoint_auth_method: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub backchannel_logout_uri: Option<String>,
}

/// RFC 7591 动态客户端注册响应（`client_secret` 仅在此次返回明文）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DynamicClientRegistrationResponse {
    pub client_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    pub client_id_issued_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_secret_expires_at: Option<i64>,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub grant_types: Vec<String>,
    pub response_types: Vec<String>,
    pub token_endpoint_auth_method: String,
    pub scope: String,
}

/// RFC 8628 设备授权成功响应。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceAuthorizationResponse {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: i64,
    pub interval: u64,
}
