//! `plugins::auth::authn`：纯认证子模块，负责凭据验签、会话与账户能力。
//! 产出强类型 `PrincipalUid` 与 `AuthContext`，不包含授权裁决逻辑。

pub use super::config::{
    AuthBackendKind, AuthConfig, AuthGuardConfig, AuthPolicy, GuardPathConfig, PasswordConfig,
};
pub use super::ctx::AppCtxAuth;
pub use super::guards::{AuthGuard, AuthGuards};
pub use super::jwt::crypto::{RING_PROVIDER, install_crypto_provider, jsonwebtoken};
pub use super::jwt::{IdentityClaimConfig, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial};
pub use super::layer::{AnonymousPaths, AnonymousRule};
pub use super::login_page::{login_url, return_path};
pub use super::metrics::{AuthMetrics, AuthOutcome, AuthStoreOrigin};
pub use super::observer::{AuthEvent, AuthObserver};
pub use super::password::{PasswordCheck, PasswordVerifier, PasswordVerifyError};
pub use super::pat::{AlwaysValidSession, PersonalAccessTokens};
pub use super::rate_limit::{
    AUTH_IDENTIFIER_QUOTA, AUTH_IDENTIFIER_SOURCE_QUOTA, AUTH_SOURCE_QUOTA, AuthRateLimiter,
    AuthRateQuotas,
};
pub use super::recent_auth::{
    PASSWORD_CONFIRMATION_QUOTA, RECENT_AUTH_HEADER, RECENT_AUTH_LIFETIME, RECENT_AUTH_QUOTA,
    RECENT_AUTH_SESSION_KEY, RecentAuth, RequireRecentAuth, RequireRecentAuthService,
    require_recent_auth,
};
pub use super::scope::TokenScope;
pub use super::stateful::{
    AuthAudit, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessionValidator,
    AuthSessions, AuthStore, IssuedToken, LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope,
    SharedAuthStore, StatefulAuthConfig, StoredAuthSession, UnavailableCause,
};
pub use super::two_factor::setup::{
    RECOVERY_CODE_COUNT, TOTP_SETUP_LIFETIME, TotpAccounts, TotpEnrollment, TotpSetup,
};
pub use super::two_factor::totp::{
    TOTP_STEP_SECONDS, TotpError, TotpSecret, hash_recovery_code, matches_recovery_code,
    recovery_codes,
};
pub use super::two_factor::{
    LOGIN_CHALLENGE_LIFETIME, LoginStep, PendingLogin, StoredTotp, TWO_FACTOR_QUOTA,
    TwoFactorAccounts, TwoFactorLogin,
};

#[cfg(feature = "auth-oauth")]
pub use super::oauth::{
    APPLE_ISSUER, AppleClientSecretConfig, AppleFormPostUser, AppleUserName, CacheOAuthStateStore,
    DEFAULT_APPLE_CLIENT_SECRET_LIFETIME, DEFAULT_CLOCK_SKEW, DEFAULT_DISCOVERY_TTL,
    DEFAULT_JWKS_MIN_REFRESH_INTERVAL, DEFAULT_JWKS_TTL, DEFAULT_OAUTH_STATE_KEY_PREFIX,
    DEFAULT_OAUTH_USED_TTL, DEFAULT_STATE_LIFETIME, JwksCache, MAX_APPLE_CLIENT_SECRET_LIFETIME,
    MemoryOAuthIdentityStore, OAUTH_IDENTITIES_TABLE, OAuthAuthorizationOptions,
    OAuthAuthorizationStart, OAuthClient, OAuthClientConfig, OAuthEmailMatch, OAuthError,
    OAuthIdentityLink, OAuthIdentityProfile, OAuthIdentityStore, OAuthPendingState,
    OAuthProviderConfig, OAuthStateStore, OAuthStoredState, OAuthTokenResponse, OAuthUserInfo,
    OidcClaims, OidcDiscoveryDocument, TELEGRAM_MAX_FUTURE_SKEW, TelegramLoginPayload,
    TelegramMiniAppData, TelegramMiniAppUser, can_auto_link_by_email, generate_apple_client_secret,
    generate_apple_client_secret_at, parse_apple_form_post_user, pkce_s256_challenge,
    resolve_email_match, verify_telegram_login, verify_telegram_mini_app_data,
    verify_telegram_mini_app_init_data,
};

#[cfg(feature = "auth-redis")]
pub use super::redis::RedisAuthStore;

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
pub use super::stateful::SqlAuthStore;
