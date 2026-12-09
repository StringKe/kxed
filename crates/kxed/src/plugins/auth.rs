#[cfg(all(
    feature = "auth-oauth",
    feature = "seaorm-migration",
    any(
        feature = "auth-sql",
        feature = "auth-sqlite",
        feature = "auth-postgres",
        feature = "auth-mysql",
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    )
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        feature = "auth-oauth",
        feature = "seaorm-migration",
        any(
            feature = "auth-sql",
            feature = "auth-sqlite",
            feature = "auth-postgres",
            feature = "auth-mysql",
            feature = "seaorm-sqlite",
            feature = "seaorm-postgres",
            feature = "seaorm-mysql"
        )
    )))
)]
pub use kxed_plugins::auth::oauth_migrations;
#[cfg(feature = "auth-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-redis")))]
pub use kxed_plugins::auth::RedisAuthStore;
#[cfg(all(
    feature = "auth-oauth",
    any(
        feature = "auth-sql",
        feature = "auth-sqlite",
        feature = "auth-postgres",
        feature = "auth-mysql",
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    )
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        feature = "auth-oauth",
        any(
            feature = "auth-sql",
            feature = "auth-sqlite",
            feature = "auth-postgres",
            feature = "auth-mysql",
            feature = "seaorm-sqlite",
            feature = "seaorm-postgres",
            feature = "seaorm-mysql"
        )
    )))
)]
pub use kxed_plugins::auth::SqlOAuthIdentityStore;
pub use kxed_plugins::auth::{
    authn, engine, sync, AppAuthzManifest, AuthSyncConfig, AuthSyncHub, AuthSyncMode,
    AuthSyncSpoke, AuthzAuditSink, AuthzDeltaSnapshot, AuthzInvalidationEvent, CedarAuthorizer,
    DeactivatePrincipalReport, EntityStatus, EntityStore, MemoryAuthzAuditSink, MemoryEntityStore,
    PullDeltaRequest, RegisterManifestAck, RoleTemplateManifest, StoreDelta, StoredEdge,
    StoredEntity, StoredPolicy, TracingAuthzAuditSink, MANIFEST_ENTITY_TYPE,
};
#[cfg(any(
    feature = "auth-sqlite",
    feature = "auth-postgres",
    feature = "auth-mysql",
    all(
        feature = "auth",
        any(
            feature = "seaorm-sqlite",
            feature = "seaorm-postgres",
            feature = "seaorm-mysql"
        )
    )
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "auth-sqlite",
        feature = "auth-postgres",
        feature = "auth-mysql",
        all(
            feature = "auth",
            any(
                feature = "seaorm-sqlite",
                feature = "seaorm-postgres",
                feature = "seaorm-mysql"
            )
        )
    )))
)]
pub use kxed_plugins::auth::{
    AuthzAuditRow, SqlAuthzAuditSink, SqlEntityStore, AUTHZ_AUDIT_LOG_TABLE, AUTH_EDGES_TABLE,
    AUTH_ENTITIES_TABLE, AUTH_POLICIES_TABLE,
};
#[cfg(all(
    feature = "seaorm-migration",
    any(
        feature = "auth-sqlite",
        feature = "auth-postgres",
        feature = "auth-mysql",
        all(
            feature = "auth",
            any(
                feature = "seaorm-sqlite",
                feature = "seaorm-postgres",
                feature = "seaorm-mysql"
            )
        )
    )
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        feature = "seaorm-migration",
        any(
            feature = "auth-sqlite",
            feature = "auth-postgres",
            feature = "auth-mysql",
            all(
                feature = "auth",
                any(
                    feature = "seaorm-sqlite",
                    feature = "seaorm-postgres",
                    feature = "seaorm-mysql"
                )
            )
        )
    )))
)]
pub use kxed_plugins::auth::authz_audit_migrations;
#[cfg(feature = "auth-otp")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-otp")))]
pub use kxed_plugins::auth::otp;
pub use kxed_plugins::auth::{
    argon2, hash_recovery_code, install_crypto_provider, jsonwebtoken, login_url,
    matches_recovery_code, recovery_codes, return_path, AlwaysValidSession, AnonymousPaths,
    AnonymousRule, AppCtxAuth, AuthAudit, AuthBackendKind, AuthCapability, AuthConfig, AuthError,
    AuthGuard, AuthGuardConfig, AuthGuards, AuthKind, AuthMetrics, AuthOutcome, AuthPlugin,
    AuthPolicy, AuthPrincipal, AuthSessionInfo, AuthSessionValidator, AuthSessions, AuthStore,
    AuthStoreOrigin, GuardPathConfig, IdentityClaimConfig, IssuedToken, JwtAlgorithm, JwtConfig,
    JwtKeyConfig, JwtKeyMaterial, LoginOptions, LoginPageRegistration, LoginPolicy, LoginStep,
    MemoryAuthStore, PasswordConfig, PasswordVerifier, PasswordVerifyError, PendingLogin,
    PersonalAccessTokens, RevokeScope, SharedAuthStore, StatefulAuthConfig, StoredAuthSession,
    StoredTotp, TokenScope, TotpError, TotpSecret, TwoFactorAccounts, TwoFactorLogin,
    UnavailableCause, LOGIN_CHALLENGE_LIFETIME, RING_PROVIDER, TOTP_STEP_SECONDS, TWO_FACTOR_QUOTA,
};
#[cfg(feature = "auth-oauth")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth")))]
pub use kxed_plugins::auth::{
    can_auto_link_by_email, pkce_s256_challenge, resolve_email_match, verify_telegram_login,
    JwksCache, MemoryOAuthIdentityStore, OAuthAuthorizationOptions, OAuthAuthorizationStart,
    OAuthClient, OAuthClientConfig, OAuthEmailMatch, OAuthError, OAuthIdentityLink,
    OAuthIdentityProfile, OAuthIdentityStore, OAuthPendingState, OAuthProviderConfig,
    OAuthTokenResponse, OAuthUserInfo, OidcClaims, OidcDiscoveryDocument, TelegramLoginPayload,
    DEFAULT_CLOCK_SKEW, DEFAULT_DISCOVERY_TTL, DEFAULT_JWKS_MIN_REFRESH_INTERVAL, DEFAULT_JWKS_TTL,
    DEFAULT_STATE_LIFETIME, OAUTH_IDENTITIES_TABLE, TELEGRAM_MAX_FUTURE_SKEW,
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
    feature = "auth-sql",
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
        feature = "auth-sql",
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
