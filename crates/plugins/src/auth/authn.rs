//! `plugins::auth::authn`：纯认证子模块。
//!
//! 负责凭据解析与验签（Bearer / PAT / JWT / Cookie / OAuth / OIDC / Telegram）、
//! 可组合的无状态账户能力（密码哈希、登录限流、TOTP / 恢复码）、有状态会话签发与撤销以及长连接 `IdentityRevalidation`；
//! 产出强类型 `PrincipalUid` 与完整 `AuthContext`，不包含任何授权裁决或权限快照逻辑。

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
    can_auto_link_by_email, pkce_s256_challenge, resolve_email_match, verify_telegram_login,
    JwksCache, MemoryOAuthIdentityStore, OAuthAuthorizationOptions, OAuthAuthorizationStart,
    OAuthClient, OAuthClientConfig, OAuthEmailMatch, OAuthError, OAuthIdentityLink,
    OAuthIdentityProfile, OAuthIdentityStore, OAuthPendingState, OAuthProviderConfig,
    OAuthTokenResponse, OAuthUserInfo, OidcClaims, OidcDiscoveryDocument, TelegramLoginPayload,
    DEFAULT_CLOCK_SKEW, DEFAULT_DISCOVERY_TTL, DEFAULT_JWKS_MIN_REFRESH_INTERVAL,
    DEFAULT_JWKS_TTL, DEFAULT_STATE_LIFETIME, OAUTH_IDENTITIES_TABLE, TELEGRAM_MAX_FUTURE_SKEW,
};

#[cfg(feature = "auth-redis")]
pub use super::redis::RedisAuthStore;

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
pub use super::stateful::SqlAuthStore;
