mod authorize;
mod client_admin;
mod client_cache;
mod client_grants;
mod client_validate;
mod consent;
mod device;
mod issue;
mod logout;
mod manage;
mod oidc;
mod refresh;
mod register;
mod revocation_status;
mod token;

pub use authorize::{AuthorizeDecision, AuthorizeRequest, ConsentDecision, ConsentPrompt};
pub use client_admin::{CreateClientInput, CreatedClientResult, UpdateClientInput};
pub use client_grants::{RevokeGrantResult, RotatedClientSecret};
pub use device::{DeviceAuthorizeRequest, DeviceVerifyOutcome};
pub use logout::{LogoutRequest, LogoutResolution};
pub use manage::{ClientCredentials, IntrospectRequest, RevokeRequest};
pub use revocation_status::{
    RevocationStatusRequest, RevocationStatusResponse, MAX_REVOCATION_STATUS_SUBS,
};
pub use token::TokenRequest;

use self::client_cache::ClientCache;
use super::crypto::{hash_secret, now_unix_secs};
use super::{
    AuthorizationServerMetadata, DefaultOAuthPageRenderer, JwkDocument, OAuthAuditEvent,
    OAuthAuditKind, OAuthAuditSink, OAuthBackchannelFailureHook, OAuthClientType,
    OAuthPageRenderer, OAuthProviderConfig, OAuthProviderError, OAuthProviderStore,
    OAuthSubjectSource, ProtectedResourceMetadata, SigningKeySet, StaticClientConfig, StoredClient,
    StoredClientSecret, TracingOAuthAuditSink, GRANT_AUTHORIZATION_CODE, GRANT_CLIENT_CREDENTIALS,
    GRANT_DEVICE_CODE, GRANT_REFRESH_TOKEN,
};
use crate::http_client::HttpClient;
use crate::security::RateLimiter;
use kxed_core::ExposeSecret;
use std::sync::Arc;
use zeroize::Zeroizing;

/// OAuth 2.1 / OIDC / Device Code 核心协议服务（可嵌入插件或独立挂载在测试与多实例路由中）。
#[derive(Clone)]
pub struct OAuthProviderService {
    pub(crate) config: Arc<OAuthProviderConfig>,
    pub(crate) keys: Arc<SigningKeySet>,
    pub(crate) store: Arc<dyn OAuthProviderStore>,
    pub(crate) subjects: Arc<dyn OAuthSubjectSource>,
    pub(crate) audit: Arc<dyn OAuthAuditSink>,
    pub(crate) page_renderer: Arc<dyn OAuthPageRenderer>,
    pub(crate) backchannel_failure_hook: Option<Arc<dyn OAuthBackchannelFailureHook>>,
    pub(crate) client_cache: Arc<ClientCache>,
    pub(crate) csrf_secret: Arc<Zeroizing<[u8; 32]>>,
    pub(crate) http: Option<HttpClient>,
    pub(crate) rate_limiter: Option<RateLimiter>,
    pub(crate) instance_id: String,
}

impl std::fmt::Debug for OAuthProviderService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthProviderService")
            .field("issuer", &self.config.issuer)
            .field("path_prefix", &self.config.path_prefix)
            .finish_non_exhaustive()
    }
}

impl OAuthProviderService {
    /// 构造协议服务（自动派生 256-bit CSRF HMAC 密钥）。
    pub fn new(
        config: OAuthProviderConfig,
        keys: SigningKeySet,
        store: Arc<dyn OAuthProviderStore>,
        subjects: Arc<dyn OAuthSubjectSource>,
    ) -> Result<Self, OAuthProviderError> {
        let mut csrf_bytes = [0_u8; 32];
        getrandom::fill(&mut csrf_bytes).map_err(|_| OAuthProviderError::EntropyUnavailable)?;
        Ok(Self {
            config: Arc::new(config),
            keys: Arc::new(keys),
            store,
            subjects,
            audit: Arc::new(TracingOAuthAuditSink),
            page_renderer: Arc::new(DefaultOAuthPageRenderer),
            backchannel_failure_hook: None,
            client_cache: Arc::new(ClientCache::default()),
            csrf_secret: Arc::new(Zeroizing::new(csrf_bytes)),
            http: None,
            rate_limiter: None,
            instance_id: format!("oauth-{}", uuid::Uuid::new_v4()),
        })
    }

    /// 注入自定义审计接收器。
    #[must_use]
    pub fn with_audit_sink(mut self, sink: Arc<dyn OAuthAuditSink>) -> Self {
        self.audit = sink;
        self
    }

    /// 注入自定义 OAuth 交互页面渲染器（同意屏、登出确认页、错误页）。
    #[must_use]
    pub fn with_page_renderer(mut self, renderer: Arc<dyn OAuthPageRenderer>) -> Self {
        self.page_renderer = renderer;
        self
    }

    /// 读取当前页面渲染器。
    pub fn page_renderer(&self) -> &Arc<dyn OAuthPageRenderer> {
        &self.page_renderer
    }

    /// 注入 Back-Channel Logout 重试耗尽永久失败时的告警钩子。
    #[must_use]
    pub fn with_backchannel_failure_hook(
        mut self,
        hook: Arc<dyn OAuthBackchannelFailureHook>,
    ) -> Self {
        self.backchannel_failure_hook = Some(hook);
        self
    }

    /// 注入 HTTP 客户端（用于 Back-Channel Logout 1.0 外发投递）。
    #[must_use]
    pub fn with_http_client(mut self, http: HttpClient) -> Self {
        self.http = Some(http);
        self
    }

    /// 注入限流器（优先复用 `SecurityPlugin` 发布的共享限流器）。
    #[must_use]
    pub fn with_rate_limiter(mut self, limiter: RateLimiter) -> Self {
        self.rate_limiter = Some(limiter);
        self
    }

    /// 覆写固定 CSRF HMAC 密钥（集群多实例部署时从 `app.key` 派生共享密钥，保证跨节点表单提交可用）。
    #[must_use]
    pub fn with_csrf_secret(mut self, secret: [u8; 32]) -> Self {
        self.csrf_secret = Arc::new(Zeroizing::new(secret));
        self
    }

    /// 将配置中声明的静态客户端同步写入底层存储。
    pub async fn sync_static_clients(&self) -> Result<(), OAuthProviderError> {
        let now = now_unix_secs()?;
        for static_client in &self.config.clients {
            let record = static_client_to_stored(static_client, now);
            let cid = record.client_id.clone();
            self.store.upsert_client(record.clone()).await?;
            self.client_cache.put(&cid, Some(record));
        }
        Ok(())
    }

    /// 读取当前配置。
    pub fn config(&self) -> &OAuthProviderConfig {
        &self.config
    }

    /// 读取公开验签密钥集（供同进程资源服务器直接复用离线验签）。
    pub fn verifying_keys(&self) -> super::VerifyingKeySet {
        self.keys.verifying_set()
    }

    /// 读取底层持久化存储句柄。
    pub fn store(&self) -> &Arc<dyn OAuthProviderStore> {
        &self.store
    }

    /// 导出当前公开 JWKS 文档（RFC 7517）。
    pub fn jwks(&self) -> JwkDocument {
        self.keys.jwks()
    }

    /// 生成 OIDC Discovery 1.0 与 RFC 8414 授权服务器元数据文档。
    pub fn metadata(&self) -> AuthorizationServerMetadata {
        let iss = self.config.issuer.trim_end_matches('/');
        let prefix = self.config.path_prefix.trim_end_matches('/');
        let endpoint = |suffix: &str| format!("{iss}{prefix}{suffix}");
        let mut grants = vec![
            GRANT_AUTHORIZATION_CODE.to_owned(),
            GRANT_REFRESH_TOKEN.to_owned(),
            GRANT_CLIENT_CREDENTIALS.to_owned(),
            GRANT_DEVICE_CODE.to_owned(),
        ];
        grants.dedup();
        AuthorizationServerMetadata {
            issuer: iss.to_owned(),
            authorization_endpoint: endpoint("/authorize"),
            token_endpoint: endpoint("/token"),
            userinfo_endpoint: endpoint("/userinfo"),
            jwks_uri: format!("{iss}/.well-known/jwks.json"),
            revocation_endpoint: endpoint("/revoke"),
            introspection_endpoint: endpoint("/introspect"),
            end_session_endpoint: endpoint("/logout"),
            device_authorization_endpoint: endpoint("/device_authorization"),
            registration_endpoint: self
                .config
                .dynamic_registration
                .enabled
                .then(|| endpoint("/register")),
            response_types_supported: vec!["code".to_owned()],
            grant_types_supported: grants,
            subject_types_supported: vec!["public".to_owned()],
            id_token_signing_alg_values_supported: self.keys.algorithms(),
            scopes_supported: self.config.scopes_supported.clone(),
            token_endpoint_auth_methods_supported: vec![
                "client_secret_basic".to_owned(),
                "client_secret_post".to_owned(),
                "none".to_owned(),
            ],
            code_challenge_methods_supported: vec!["S256".to_owned()],
            claims_supported: vec![
                "sub".to_owned(),
                "iss".to_owned(),
                "aud".to_owned(),
                "exp".to_owned(),
                "iat".to_owned(),
                "auth_time".to_owned(),
                "nonce".to_owned(),
                "sid".to_owned(),
                "acr".to_owned(),
                "amr".to_owned(),
                "tid".to_owned(),
                "name".to_owned(),
                "preferred_username".to_owned(),
                "email".to_owned(),
                "email_verified".to_owned(),
                "phone_number".to_owned(),
                "phone_number_verified".to_owned(),
                "picture".to_owned(),
            ],
            backchannel_logout_supported: true,
            backchannel_logout_session_supported: true,
        }
    }

    /// 当启用 `protected_resource` 时返回 RFC 9728 受保护资源元数据。
    pub fn protected_resource_metadata(&self) -> Option<ProtectedResourceMetadata> {
        let cfg = &self.config.protected_resource;
        if !cfg.enabled {
            return None;
        }
        let scopes = if cfg.scopes_supported.is_empty() {
            self.config.scopes_supported.clone()
        } else {
            cfg.scopes_supported.clone()
        };
        Some(ProtectedResourceMetadata {
            resource: cfg.resource.clone(),
            authorization_servers: vec![self.config.issuer.trim_end_matches('/').to_owned()],
            bearer_methods_supported: vec!["header".to_owned()],
            scopes_supported: scopes,
            resource_documentation: cfg.resource_documentation.clone(),
        })
    }

    pub(crate) fn emit_audit(&self, event: OAuthAuditEvent) {
        self.audit.record(event);
    }

    pub(crate) fn audit_event(&self, kind: OAuthAuditKind, now: i64) -> OAuthAuditEvent {
        OAuthAuditEvent::new(kind, now)
    }
}

fn static_client_to_stored(cfg: &StaticClientConfig, now: i64) -> StoredClient {
    let (is_confidential, client_secret_hash, is_active) = if let Some(secret) =
        cfg.client_secret.as_ref()
    {
        (true, Some(hash_secret(secret.expose_secret())), true)
    } else if let Some(env_name) = cfg
        .client_secret_env
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match std::env::var(env_name)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
        {
            Some(secret) => (true, Some(hash_secret(&secret)), true),
            None => {
                tracing::warn!(
                    client_id = %cfg.client_id,
                    secret_env = %env_name,
                    "oauth_provider static client secret env var is unset; marking client inactive"
                );
                (true, None, false)
            }
        }
    } else {
        (false, None, true)
    };
    let secrets = client_secret_hash
        .as_ref()
        .map(|hash| {
            vec![StoredClientSecret {
                id: "static".to_owned(),
                secret_hash: hash.clone(),
                prefix: "static".to_owned(),
                created_at: now,
                expires_at: None,
                revoked_at: None,
                last_used_at: None,
            }]
        })
        .unwrap_or_default();
    StoredClient {
        client_id: cfg.client_id.clone(),
        client_name: cfg
            .client_name
            .clone()
            .unwrap_or_else(|| cfg.client_id.clone()),
        is_confidential,
        client_secret_hash,
        is_active,
        skip_consent: cfg.skip_consent,
        access_token_format: cfg.access_token_format,
        redirect_uris: cfg.redirect_uris.clone(),
        post_logout_redirect_uris: cfg.post_logout_redirect_uris.clone(),
        grant_types: cfg.grant_types.clone(),
        response_types: cfg.response_types.clone(),
        allowed_scopes: cfg.allowed_scopes.clone(),
        audiences: cfg.audiences.clone(),
        backchannel_logout_uri: cfg.backchannel_logout_uri.clone(),
        is_dynamic: false,
        created_at: now,
        client_type: if is_confidential {
            OAuthClientType::Confidential
        } else {
            OAuthClientType::Public
        },
        description: None,
        logo_uri: None,
        client_uri: None,
        policy_uri: None,
        allowed_claims: Vec::new(),
        allowed_app_roles: Vec::new(),
        secrets,
        last_used_at: None,
    }
}
