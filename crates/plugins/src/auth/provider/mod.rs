//! OAuth 2.1 授权服务器、OpenID Connect 1.0 身份提供方（OP）、RFC 8628 Device Code 与资源服务器令牌校验模块。

mod audit;
mod config;
pub(crate) mod crypto;
mod error;
mod http;
mod keys;
mod logout;
mod model;
mod pages;
mod plugin;
mod plugin_store;
mod resource;
mod service;
mod store;
mod subject;
mod worker_watch;

pub use audit::{OAuthAuditEvent, OAuthAuditKind, OAuthAuditSink, TracingOAuthAuditSink};
pub use config::{
    AccessTokenFormat, DEFAULT_ACCESS_TOKEN_LIFETIME, DEFAULT_CLOCK_SKEW, DEFAULT_CODE_LIFETIME,
    DEFAULT_DEVICE_CODE_LIFETIME, DEFAULT_DEVICE_POLL_INTERVAL, DEFAULT_ID_TOKEN_LIFETIME,
    DEFAULT_LOGOUT_TOKEN_LIFETIME, DEFAULT_PATH_PREFIX, DEFAULT_REFRESH_TOKEN_LIFETIME,
    DynamicRegistrationConfig, OAuthProviderBackendKind, OAuthProviderConfig,
    ProtectedResourceConfig, SigningKeyConfig, StaticClientConfig,
};
pub use error::{
    OAuthErrorCode, OAuthProviderError, bearer_www_authenticate_header,
    bearer_www_authenticate_header_value,
};
pub use http::router as oauth_provider_router;
pub use keys::{
    JwkDocument, JwkKey, SigningAlgorithm, SigningKey, SigningKeySet, VerifyingKey, VerifyingKeySet,
};
pub use logout::{BackchannelLogoutFailure, OAuthBackchannelFailureHook};
pub use model::{
    AuthorizationServerMetadata, BACKCHANNEL_LOGOUT_EVENT, DeviceAuthorizationResponse,
    DeviceCodeStatus, DynamicClientRegistrationRequest, DynamicClientRegistrationResponse,
    GRANT_AUTHORIZATION_CODE, GRANT_CLIENT_CREDENTIALS, GRANT_DEVICE_CODE, GRANT_REFRESH_TOKEN,
    IntrospectionResponse, LogoutDeliveryJob, LogoutDeliveryStatus, OAuthClientType,
    PROTECTED_RESOURCE_METADATA_PATH, ProtectedResourceMetadata, StoredAuthCode, StoredClient,
    StoredClientSecret, StoredConsent, StoredDeviceCode, StoredToken, StoredTokenKind,
    TokenIssueResponse, protected_resource_metadata_router,
};
pub use pages::{
    ConsentRenderCtx, DefaultOAuthPageRenderer, LogoutConfirmRenderCtx, OAuthPageRenderer,
    OAuthPageResponse,
};
pub use plugin::{AppCtxOAuthProvider, OAuthProviderCapability, OAuthProviderPlugin};
pub use resource::{
    OAuthBearer, OAuthResourceConfig, OAuthResourceLayer, OAuthResourceMiddleware,
    OAuthResourceVerifier, VerifiedAccessToken,
};
pub use service::{
    AuthorizeDecision, AuthorizeRequest, ClientCredentials, ConsentDecision, ConsentPrompt,
    CreateClientInput, CreatedClientResult, DeviceAuthorizeRequest, DeviceVerifyOutcome,
    IntrospectRequest, LogoutRequest, LogoutResolution, MAX_REVOCATION_STATUS_SUBS,
    OAuthProviderService, RevocationStatusRequest, RevocationStatusResponse, RevokeGrantResult,
    RevokeRequest, RotatedClientSecret, TokenRequest, UpdateClientInput,
};
#[cfg(any(
    feature = "auth-redis",
    all(feature = "auth-oauth-provider", feature = "redis")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "auth-redis",
        all(feature = "auth-oauth-provider", feature = "redis")
    )))
)]
pub use store::RedisOAuthProviderStore;
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth-oauth-provider", feature = "seaorm")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "auth-sql",
        all(feature = "auth-oauth-provider", feature = "seaorm")
    )))
)]
pub use store::SqlOAuthProviderStore;
pub use store::{
    AuthCodeConsumeResult, DEFAULT_OAUTH_AUTH_CODES_TABLE, DEFAULT_OAUTH_CLIENTS_TABLE,
    DEFAULT_OAUTH_CONSENTS_TABLE, DEFAULT_OAUTH_DEVICE_CODES_TABLE,
    DEFAULT_OAUTH_LOGOUT_DELIVERIES_TABLE, DEFAULT_OAUTH_TOKENS_TABLE, DevicePollResult,
    MemoryOAuthProviderStore, OAuthProviderStore, OAuthProviderTables, ProviderStoreFuture,
    RefreshConsumeResult,
};
#[cfg(all(
    any(
        feature = "auth-sql",
        all(feature = "auth-oauth-provider", feature = "seaorm")
    ),
    feature = "seaorm-migration"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        any(
            feature = "auth-sql",
            all(feature = "auth-oauth-provider", feature = "seaorm")
        ),
        feature = "seaorm-migration"
    )))
)]
pub use store::{oauth_provider_migrations, oauth_provider_migrations_with_tables};
pub use subject::{
    AuthenticatedSubject, ClientAccessDecision, LogoutOutcome, OAuthSubjectSource, SubjectClaims,
    SubjectFuture, SubjectRevocationStatus,
};

#[cfg(test)]
mod tests;
