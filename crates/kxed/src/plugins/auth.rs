pub use kxed_plugins::auth::{
    argon2, hash_recovery_code, install_crypto_provider, jsonwebtoken, login_url,
    matches_recovery_code, recovery_codes, return_path, AnonymousPaths, AnonymousRule, AppCtxAuth,
    AuthAudit, AuthCapability, AuthConfig, AuthError, AuthGuard, AuthGuardConfig, AuthGuards,
    AuthKind, AuthMetrics, AuthOutcome, AuthPlugin, AuthPolicy, AuthPrincipal, AuthSessionInfo,
    AuthSessionValidator, AuthSessions, AuthStore, AuthStoreOrigin, GuardPathConfig,
    IdentityClaimConfig, IssuedToken, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial,
    LoginOptions, LoginPageRegistration, LoginPolicy, LoginStep, MemoryAuthStore, PasswordConfig,
    PasswordVerifier, PasswordVerifyError, PendingLogin, RevokeScope, SharedAuthStore,
    StatefulAuthConfig, StoredAuthSession, StoredTotp, TokenScope, TotpError, TotpSecret,
    TwoFactorAccounts, TwoFactorLogin, UnavailableCause, LOGIN_CHALLENGE_LIFETIME, RING_PROVIDER,
    TOTP_STEP_SECONDS, TWO_FACTOR_QUOTA,
};
pub use kxed_plugins::auth::{
    require_recent_auth, AuthEvent, AuthObserver, AuthRateLimiter, AuthRateQuotas,
    BuiltinAccountsCapability, PasswordCheck, RecentAuth, RequireRecentAuth,
    RequireRecentAuthService, TotpAccounts, TotpEnrollment, TotpSetup, AUTH_IDENTIFIER_QUOTA,
    AUTH_IDENTIFIER_SOURCE_QUOTA, AUTH_SOURCE_QUOTA, PASSWORD_CONFIRMATION_QUOTA,
    RECENT_AUTH_HEADER, RECENT_AUTH_LIFETIME, RECENT_AUTH_QUOTA, RECENT_AUTH_SESSION_KEY,
    RECOVERY_CODE_COUNT, TOTP_SETUP_LIFETIME,
};
#[cfg(any(
    feature = "auth-sqlite",
    feature = "auth-postgres",
    feature = "auth-mysql",
    feature = "seaorm-sqlite",
    feature = "seaorm-postgres",
    feature = "seaorm-mysql"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "auth-sqlite",
        feature = "auth-postgres",
        feature = "auth-mysql",
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    )))
)]
pub use kxed_plugins::auth::{
    sea_orm, user_recovery_codes, users, AccountApiPlugin, SeaOrmAccounts, SqlAuthStore, TotpRekey,
    ACCOUNT_API_CONFIRMATION_AGE, ACCOUNT_LOGIN_QUOTA, LOGIN_QUOTA, MIN_PASSWORD_CHARS,
    SOURCE_QUOTA,
};
