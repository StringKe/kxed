//! 统一安全插件（单段 `[auth]` 配置），内分四个清晰子模块：
//! - [`authn`]：纯认证层（凭据验签、有状态会话、无状态账户能力与 `IdentityRevalidation`）
//! - [`engine`]：单机原生 Cedar 授权引擎、TPE 列表过滤器、统一 `EntityStore` 与全量审计
//! - [`sync`]：可选多实例 / Mesh 同步适配器（`AppAuthzManifest`、增量快照与失效广播）
//! - [`otp`]（feature `auth-otp`）：一次性验证码签发与校验

pub mod authn;
mod commands;
mod config;
mod config_validate;
mod ctx;
pub mod engine;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod guards;
mod jwt;
mod layer;
mod login_page;
mod metrics;
#[cfg(feature = "auth-oauth")]
mod oauth;
mod observer;
#[cfg(feature = "auth-otp")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-otp")))]
pub mod otp;
#[cfg(feature = "auth-passkey")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-passkey")))]
pub mod passkey;
mod password;
mod pat;
mod plugin;
mod rate_limit;
mod recent_auth;
#[cfg(feature = "auth-redis")]
mod redis;
mod scope;
mod stateful;
pub mod sync;
mod two_factor;

pub use config::{
    AuthBackendKind, AuthConfig, AuthGuardConfig, AuthPolicy, GuardPathConfig, PasswordConfig,
};
pub use ctx::AppCtxAuth;
pub use guards::{AuthGuard, AuthGuards};
pub use jwt::crypto::{install_crypto_provider, jsonwebtoken, RING_PROVIDER};
pub use jwt::{IdentityClaimConfig, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial};
pub use layer::{AnonymousPaths, AnonymousRule};
#[cfg(feature = "livecell-fly")]
pub(crate) use layer::{StatelessCookieFallback, StatelessCookieVerifier};
pub use login_page::{login_url, return_path};
pub use metrics::{AuthMetrics, AuthOutcome, AuthStoreOrigin};
#[cfg(all(
    feature = "auth-oauth",
    any(feature = "auth-sql", feature = "seaorm"),
    feature = "seaorm-migration"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        feature = "auth-oauth",
        any(feature = "auth-sql", feature = "seaorm"),
        feature = "seaorm-migration"
    )))
)]
pub use oauth::{oauth_migrations, oauth_migrations_with_tables};
#[cfg(all(feature = "auth-oauth", any(feature = "auth-sql", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(feature = "auth-oauth", any(feature = "auth-sql", feature = "seaorm"))))
)]
pub use oauth::SqlOAuthIdentityStore;
#[cfg(feature = "auth-oauth")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth")))]
pub use oauth::{
    can_auto_link_by_email, pkce_s256_challenge, resolve_email_match, verify_telegram_login,
    JwksCache, MemoryOAuthIdentityStore, OAuthAuthorizationOptions, OAuthAuthorizationStart,
    OAuthClient, OAuthClientConfig, OAuthEmailMatch, OAuthError, OAuthIdentityLink,
    OAuthIdentityProfile, OAuthIdentityStore, OAuthPendingState, OAuthProviderConfig, OAuthTables,
    OAuthTokenResponse, OAuthUserInfo, OidcClaims, OidcDiscoveryDocument, TelegramLoginPayload,
    DEFAULT_CLOCK_SKEW, DEFAULT_DISCOVERY_TTL, DEFAULT_JWKS_MIN_REFRESH_INTERVAL, DEFAULT_JWKS_TTL,
    DEFAULT_STATE_LIFETIME, OAUTH_IDENTITIES_TABLE, TELEGRAM_MAX_FUTURE_SKEW,
};
pub use observer::{AuthEvent, AuthObserver};
#[cfg(feature = "auth-passkey")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-passkey")))]
pub use passkey::{
    is_valid_passkey_name, user_uuid_for_subject, MemoryPasskeyStore, PasskeyConfig,
    PasskeyConfigError, PasskeyCredential, PasskeyStore, PasskeyStoreError, PasskeyTables,
    SharedPasskeyStore, DEFAULT_PASSKEYS_TABLE, MAX_PASSKEYS_PER_SUBJECT, MAX_PASSKEY_NAME_CHARS,
};
#[cfg(all(
    feature = "auth-passkey",
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        feature = "auth-passkey",
        any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))
    )))
)]
pub use passkey::SqlPasskeyStore;
pub use password::{PasswordCheck, PasswordVerifier, PasswordVerifyError};
pub use pat::{AlwaysValidSession, PersonalAccessTokens};
pub use plugin::{AuthCapability, AuthPlugin, DeactivatePrincipalReport, LoginPageRegistration};
pub use rate_limit::{
    AuthRateLimiter, AuthRateQuotas, AUTH_IDENTIFIER_QUOTA, AUTH_IDENTIFIER_SOURCE_QUOTA,
    AUTH_SOURCE_QUOTA,
};
pub use recent_auth::{
    require_recent_auth, RecentAuth, RequireRecentAuth, RequireRecentAuthService,
    PASSWORD_CONFIRMATION_QUOTA, RECENT_AUTH_HEADER, RECENT_AUTH_LIFETIME, RECENT_AUTH_QUOTA,
    RECENT_AUTH_SESSION_KEY,
};
#[cfg(feature = "auth-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-redis")))]
pub use redis::RedisAuthStore;
pub use scope::TokenScope;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use stateful::{AuthTables, SqlAuthStore};
pub use stateful::{
    AuthAudit, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessionValidator,
    AuthSessions, AuthStore, IssuedToken, LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope,
    SharedAuthStore, StatefulAuthConfig, StoredAuthSession, UnavailableCause,
};
pub use two_factor::setup::{
    TotpAccounts, TotpEnrollment, TotpSetup, RECOVERY_CODE_COUNT, TOTP_SETUP_LIFETIME,
};
pub use two_factor::totp::{
    hash_recovery_code, matches_recovery_code, recovery_codes, TotpError, TotpSecret,
    TOTP_STEP_SECONDS,
};
pub use two_factor::{
    LoginStep, PendingLogin, StoredTotp, TwoFactorAccounts, TwoFactorLogin,
    LOGIN_CHALLENGE_LIFETIME, TWO_FACTOR_QUOTA,
};

pub use engine::{
    AuthzAuditSink, CedarAuthorizer, EntityStatus, EntityStore, MemoryAuthzAuditSink,
    MemoryEntityStore, StoreDelta, StoredEdge, StoredEntity, StoredPolicy, TracingAuthzAuditSink,
};
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use engine::{
    AuthzAuditRow, AuthzTables, SqlAuthzAuditSink, SqlEntityStore, AUTHZ_AUDIT_LOG_TABLE,
    AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE, AUTH_POLICIES_TABLE,
};
#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    feature = "seaorm-migration"
))]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use engine::authz_audit_migrations;
pub use sync::{
    AppAuthzManifest, AuthSyncConfig, AuthSyncHub, AuthSyncMode, AuthSyncSpoke,
    AuthzDeltaSnapshot, AuthzInvalidationEvent, PullDeltaRequest, RegisterManifestAck,
    RoleTemplateManifest, MANIFEST_ENTITY_TYPE,
};
pub use argon2;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use sea_orm;

#[cfg(test)]
mod tests;

#[cfg(doctest)]
mod readme_examples {}
