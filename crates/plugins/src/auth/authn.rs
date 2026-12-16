//! `plugins::auth::authn`：纯认证子模块，负责凭据验签、会话与账户能力。
//! 产出强类型 `PrincipalUid` 与 `AuthContext`，不包含授权裁决逻辑。

pub use super::config::{
    AuthBackendKind, AuthConfig, AuthGuardConfig, AuthPolicy, GuardPathConfig, PasswordConfig,
};
pub use super::ctx::AppCtxAuth;
pub use super::guards::{AuthGuard, AuthGuards};
pub use super::jwt::crypto::{install_crypto_provider, jsonwebtoken, RING_PROVIDER};
pub use super::jwt::{IdentityClaimConfig, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial};
pub use super::layer::{AnonymousPaths, AnonymousRule};
pub use super::login_page::{login_url, return_path};
pub use super::metrics::{AuthMetrics, AuthOutcome, AuthStoreOrigin};
pub use super::observer::{AuthEvent, AuthObserver};
pub use super::password::{PasswordCheck, PasswordVerifier, PasswordVerifyError};
pub use super::pat::{AlwaysValidSession, PersonalAccessTokens};
pub use super::rate_limit::{
    AuthRateLimiter, AuthRateQuotas, AUTH_IDENTIFIER_QUOTA, AUTH_IDENTIFIER_SOURCE_QUOTA,
    AUTH_SOURCE_QUOTA,
};
pub use super::recent_auth::{
    require_recent_auth, RecentAuth, RequireRecentAuth, RequireRecentAuthService,
    PASSWORD_CONFIRMATION_QUOTA, RECENT_AUTH_HEADER, RECENT_AUTH_LIFETIME, RECENT_AUTH_QUOTA,
    RECENT_AUTH_SESSION_KEY,
};
pub use super::scope::TokenScope;
pub use super::stateful::{
    AuthAudit, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessionValidator,
    AuthSessions, AuthStore, IssuedToken, LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope,
    SharedAuthStore, StatefulAuthConfig, StoredAuthSession, UnavailableCause,
};
pub use super::two_factor::setup::{
    TotpAccounts, TotpEnrollment, TotpSetup, RECOVERY_CODE_COUNT, TOTP_SETUP_LIFETIME,
};
pub use super::two_factor::totp::{
    hash_recovery_code, matches_recovery_code, recovery_codes, TotpError, TotpSecret,
    TOTP_STEP_SECONDS,
};
pub use super::two_factor::{
    LoginStep, PendingLogin, StoredTotp, TwoFactorAccounts, TwoFactorLogin,
    LOGIN_CHALLENGE_LIFETIME, TWO_FACTOR_QUOTA,
};

#[cfg(feature = "auth-oauth")]
pub use super::oauth::{
    can_auto_link_by_email, generate_apple_client_secret, generate_apple_client_secret_at,
    parse_apple_form_post_user, pkce_s256_challenge, resolve_email_match, verify_telegram_login,
    verify_telegram_mini_app_data, verify_telegram_mini_app_init_data, AppleClientSecretConfig,
    AppleFormPostUser, AppleUserName, CacheOAuthStateStore, JwksCache, MemoryOAuthIdentityStore,
    OAuthAuthorizationOptions, OAuthAuthorizationStart, OAuthClient, OAuthClientConfig,
    OAuthEmailMatch, OAuthError, OAuthIdentityLink, OAuthIdentityProfile, OAuthIdentityStore,
    OAuthPendingState, OAuthProviderConfig, OAuthStateStore, OAuthStoredState, OAuthTokenResponse,
    OAuthUserInfo, OidcClaims, OidcDiscoveryDocument, TelegramLoginPayload, TelegramMiniAppData,
    TelegramMiniAppUser, APPLE_ISSUER, DEFAULT_APPLE_CLIENT_SECRET_LIFETIME, DEFAULT_CLOCK_SKEW,
    DEFAULT_DISCOVERY_TTL, DEFAULT_JWKS_MIN_REFRESH_INTERVAL, DEFAULT_JWKS_TTL,
    DEFAULT_OAUTH_STATE_KEY_PREFIX, DEFAULT_OAUTH_USED_TTL, DEFAULT_STATE_LIFETIME,
    MAX_APPLE_CLIENT_SECRET_LIFETIME, OAUTH_IDENTITIES_TABLE, TELEGRAM_MAX_FUTURE_SKEW,
};

#[cfg(feature = "auth-redis")]
pub use super::redis::RedisAuthStore;

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
pub use super::stateful::SqlAuthStore;
