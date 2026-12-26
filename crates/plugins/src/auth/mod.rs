//! 统一安全插件（单段 `[auth]` 配置），内分 [`authn`]（认证）、
//! [`engine`]（单机 Cedar 授权与审计）、[`sync`]（多实例同步）与 [`otp`]。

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
#[cfg(feature = "auth-oauth-provider")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth-provider")))]
pub mod provider;
mod rate_limit;
mod recent_auth;
#[cfg(feature = "auth-redis")]
mod redis;
mod scope;
mod stateful;
mod trace;
pub(crate) mod turn_caches;
#[cfg(all(test, feature = "livecell-fly"))]
pub(crate) use stateful::request_cache;

/// 在当前异步任务上开启请求/回合级的全部认证、授权闭包、身份与 viewer 缓存作用域，结束即释放。
pub(crate) fn scope_turn_auth_caches<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    turn_caches::scope(future)
}

/// 将当前任务的回合级认证、授权闭包、身份与 viewer 缓存句柄带入新 spawn 的任务（仅限本回合生命周期）。
#[cfg(feature = "livecell")]
pub(crate) fn carry_turn_auth_caches<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    turn_caches::carry(future)
}

/// 清空当前请求/回合内的全部认证、授权闭包、身份与 viewer 缓存，防止同回合写后读到陈旧权限或会话状态。
#[cfg(feature = "identity")]
pub(crate) fn invalidate_turn_auth_caches() {
    turn_caches::invalidate_all();
}
pub mod sync;
mod two_factor;

pub use config::{
    AuthBackendKind, AuthConfig, AuthGuardConfig, AuthPolicy, GuardPathConfig, PasswordConfig,
};
pub use ctx::AppCtxAuth;
pub use guards::{AuthGuard, AuthGuards};
pub use jwt::crypto::{RING_PROVIDER, install_crypto_provider, jsonwebtoken};
pub use jwt::{IdentityClaimConfig, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial};
pub use layer::{AnonymousPaths, AnonymousRule};
#[cfg(feature = "livecell-fly")]
pub(crate) use layer::{
    StatelessCookieFallback, StatelessCookieOutcome, StatelessCookieVerifier,
    VerifiedStatelessCookie,
};
pub use login_page::{login_url, return_path};
pub use metrics::{AuthMetrics, AuthOutcome, AuthStoreOrigin};
#[cfg(all(feature = "auth-oauth", any(feature = "auth-sql", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(feature = "auth-oauth", any(feature = "auth-sql", feature = "seaorm"))))
)]
pub use oauth::SqlOAuthIdentityStore;
#[cfg(feature = "auth-oauth")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth")))]
pub use oauth::{
    APPLE_ISSUER, AppleClientSecretConfig, AppleFormPostUser, AppleUserName, CacheOAuthStateStore,
    DEFAULT_APPLE_CLIENT_SECRET_LIFETIME, DEFAULT_CLOCK_SKEW, DEFAULT_DISCOVERY_TTL,
    DEFAULT_JWKS_MIN_REFRESH_INTERVAL, DEFAULT_JWKS_TTL, DEFAULT_OAUTH_STATE_KEY_PREFIX,
    DEFAULT_OAUTH_USED_TTL, DEFAULT_STATE_LIFETIME, JwksCache, MAX_APPLE_CLIENT_SECRET_LIFETIME,
    MemoryOAuthIdentityStore, OAUTH_IDENTITIES_TABLE, OAuthAuthorizationOptions,
    OAuthAuthorizationStart, OAuthClient, OAuthClientConfig, OAuthEmailMatch, OAuthError,
    OAuthIdentityLink, OAuthIdentityProfile, OAuthIdentityStore, OAuthPendingState,
    OAuthProviderConfig, OAuthStateStore, OAuthStoredState, OAuthTables, OAuthTokenResponse,
    OAuthUserInfo, OidcClaims, OidcDiscoveryDocument, TELEGRAM_MAX_FUTURE_SKEW,
    TelegramLoginPayload, TelegramMiniAppData, TelegramMiniAppUser, can_auto_link_by_email,
    generate_apple_client_secret, generate_apple_client_secret_at, parse_apple_form_post_user,
    pkce_s256_challenge, resolve_email_match, verify_telegram_login, verify_telegram_mini_app_data,
    verify_telegram_mini_app_init_data,
};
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
pub use observer::{AuthEvent, AuthObserver};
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
#[cfg(feature = "auth-passkey")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-passkey")))]
pub use passkey::{
    DEFAULT_PASSKEYS_TABLE, MAX_PASSKEY_NAME_CHARS, MAX_PASSKEYS_PER_SUBJECT, MemoryPasskeyStore,
    PasskeyConfig, PasskeyConfigError, PasskeyCredential, PasskeyStore, PasskeyStoreError,
    PasskeyTables, SharedPasskeyStore, is_valid_passkey_name, user_uuid_for_subject,
};
pub use password::{PasswordCheck, PasswordVerifier, PasswordVerifyError};
pub use pat::{AlwaysValidSession, PersonalAccessTokens};
#[cfg(feature = "livecell")]
pub(crate) use plugin::AdminLoginHosts;
pub use plugin::{AuthCapability, AuthPlugin, DeactivatePrincipalReport, LoginPageRegistration};
pub use rate_limit::{
    AUTH_IDENTIFIER_QUOTA, AUTH_IDENTIFIER_SOURCE_QUOTA, AUTH_SOURCE_QUOTA, AuthRateLimiter,
    AuthRateQuotas,
};
pub use recent_auth::{
    PASSWORD_CONFIRMATION_QUOTA, RECENT_AUTH_HEADER, RECENT_AUTH_LIFETIME, RECENT_AUTH_QUOTA,
    RECENT_AUTH_SESSION_KEY, RecentAuth, RequireRecentAuth, require_recent_auth,
};
#[cfg(feature = "auth-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-redis")))]
pub use redis::RedisAuthStore;
pub use scope::TokenScope;
pub use stateful::{
    AuthAudit, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessionValidator,
    AuthSessions, AuthStore, IssuedToken, LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope,
    SharedAuthStore, StatefulAuthConfig, StoredAuthSession, UnavailableCause,
};
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use stateful::{AuthTables, SqlAuthStore};
pub use two_factor::setup::{
    RECOVERY_CODE_COUNT, TOTP_SETUP_LIFETIME, TotpAccounts, TotpEnrollment, TotpSetup,
};
pub use two_factor::totp::{
    TOTP_STEP_SECONDS, TotpError, TotpSecret, hash_recovery_code, matches_recovery_code,
    recovery_codes,
};
pub use two_factor::{
    LOGIN_CHALLENGE_LIFETIME, LoginStep, PendingLogin, StoredTotp, TWO_FACTOR_QUOTA,
    TwoFactorAccounts, TwoFactorLogin,
};

pub use argon2;
#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    feature = "seaorm-migration"
))]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use engine::authz_audit_migrations;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use engine::{
    AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE, AUTH_MANIFESTS_TABLE, AUTH_POLICIES_TABLE,
    AUTH_POLICY_TEMPLATES_TABLE, AUTH_TEMPLATE_LINKS_TABLE, AUTHZ_AUDIT_LOG_TABLE, AuthzAuditRow,
    AuthzTables, SqlAuthzAuditSink, SqlEntityStore,
};
pub use engine::{
    AuthzAuditSink, CedarAuthorizer, EntityStatus, EntityStore, MemoryAuthzAuditSink,
    MemoryEntityStore, StoreDelta, StoredEdge, StoredEntity, StoredManifest, StoredPolicy,
    StoredPolicyTemplate, StoredTemplateLink, TokenAbilityMap, TracingAuthzAuditSink,
};
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use sea_orm;
#[cfg(feature = "mesh")]
pub use sync::map_mesh_pat_error;
pub use sync::{
    AppAuthzManifest, AppRoleManifestMaterializer, AppRoleMaterializeConfig,
    AuthSessionsPatVerifier, AuthSyncConfig, AuthSyncHub, AuthSyncMode, AuthSyncSpoke,
    AuthzDeltaSnapshot, AuthzInvalidationEvent, AuthzInvalidationFailure, AuthzInvalidationReport,
    HubPatVerifier, MANIFEST_ENTITY_TYPE, MAX_MANIFEST_BYTES, MESH_METHOD_MANIFEST_STATUS,
    MESH_METHOD_VERIFY_PAT, ManifestMaterializer, ManifestStatusRequest, ManifestStatusResponse,
    PullDeltaRequest, RegisterManifestAck, RegisterManifestOpen, RoleTemplateManifest,
    SpokeManifestStatus, SubjectActiveCheck, VerifyPatRequest, VerifyPatResponse,
    parse_bearer_header,
};

#[cfg(test)]
mod tests;

#[cfg(doctest)]
mod readme_examples {}
