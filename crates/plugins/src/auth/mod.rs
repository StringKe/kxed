//! 认证插件：提供服务端可撤销令牌与 Cookie 会话、JWT 验签、Argon2id 密码运算、两步验证以及可选的内置 SeaORM 账户表，确保 HTTP 请求与长连接的身份状态和撤销语义一致。

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod account_api;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod accounts;
mod commands;
mod config;
mod config_validate;
mod ctx;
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
mod password;
mod pat;
mod plugin;
mod rate_limit;
mod recent_auth;
#[cfg(feature = "auth-redis")]
mod redis;
mod scope;
mod stateful;
pub(crate) use crate::sync;
mod two_factor;

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use account_api::{AccountApiPlugin, ACCOUNT_API_CONFIRMATION_AGE};
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use accounts::{
    user_recovery_codes, users, SeaOrmAccounts, TotpRekey, ACCOUNT_LOGIN_QUOTA, LOGIN_QUOTA,
    MIN_PASSWORD_CHARS, SOURCE_QUOTA,
};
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
pub use oauth::oauth_migrations;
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
    OAuthIdentityProfile, OAuthIdentityStore, OAuthPendingState, OAuthProviderConfig,
    OAuthTokenResponse, OAuthUserInfo, OidcClaims, OidcDiscoveryDocument, TelegramLoginPayload,
    DEFAULT_CLOCK_SKEW, DEFAULT_DISCOVERY_TTL, DEFAULT_JWKS_MIN_REFRESH_INTERVAL, DEFAULT_JWKS_TTL,
    DEFAULT_STATE_LIFETIME, OAUTH_IDENTITIES_TABLE, TELEGRAM_MAX_FUTURE_SKEW,
};
pub use observer::{AuthEvent, AuthObserver};
pub use password::{PasswordCheck, PasswordVerifier, PasswordVerifyError};
pub use pat::{AlwaysValidSession, PersonalAccessTokens};
pub use plugin::{AuthCapability, AuthPlugin, BuiltinAccountsCapability, LoginPageRegistration};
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
pub use stateful::SqlAuthStore;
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
