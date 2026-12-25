#[cfg(feature = "auth-redis")]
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
pub use kxed_plugins::auth::SqlOAuthIdentityStore;
#[cfg(all(
    feature = "auth-passkey",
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
pub use kxed_plugins::auth::SqlPasskeyStore;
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
pub use kxed_plugins::auth::authz_audit_migrations;
#[cfg(feature = "mesh")]
pub use kxed_plugins::auth::map_mesh_pat_error;
#[cfg(feature = "auth-otp")]
pub use kxed_plugins::auth::otp;
#[cfg(feature = "auth-oauth-provider")]
pub use kxed_plugins::auth::provider;
#[cfg(feature = "auth-oauth")]
pub use kxed_plugins::auth::{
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
pub use kxed_plugins::auth::{
    AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE, AUTH_MANIFESTS_TABLE, AUTH_POLICIES_TABLE,
    AUTH_POLICY_TEMPLATES_TABLE, AUTH_TEMPLATE_LINKS_TABLE, AUTHZ_AUDIT_LOG_TABLE, AuthzAuditRow,
    AuthzTables, SqlAuthzAuditSink, SqlEntityStore,
};
pub use kxed_plugins::auth::{
    AUTH_IDENTIFIER_QUOTA, AUTH_IDENTIFIER_SOURCE_QUOTA, AUTH_SOURCE_QUOTA, AuthEvent,
    AuthObserver, AuthRateLimiter, AuthRateQuotas, PASSWORD_CONFIRMATION_QUOTA, PasswordCheck,
    RECENT_AUTH_HEADER, RECENT_AUTH_LIFETIME, RECENT_AUTH_QUOTA, RECENT_AUTH_SESSION_KEY,
    RECOVERY_CODE_COUNT, RecentAuth, RequireRecentAuth, RequireRecentAuthService,
    TOTP_SETUP_LIFETIME, TotpAccounts, TotpEnrollment, TotpSetup, require_recent_auth,
};
pub use kxed_plugins::auth::{
    AlwaysValidSession, AnonymousPaths, AnonymousRule, AppCtxAuth, AuthAudit, AuthBackendKind,
    AuthCapability, AuthConfig, AuthError, AuthGuard, AuthGuardConfig, AuthGuards, AuthKind,
    AuthMetrics, AuthOutcome, AuthPlugin, AuthPolicy, AuthPrincipal, AuthSessionInfo,
    AuthSessionValidator, AuthSessions, AuthStore, AuthStoreOrigin, GuardPathConfig,
    IdentityClaimConfig, IssuedToken, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial,
    LOGIN_CHALLENGE_LIFETIME, LoginOptions, LoginPageRegistration, LoginPolicy, LoginStep,
    MemoryAuthStore, PasswordConfig, PasswordVerifier, PasswordVerifyError, PendingLogin,
    PersonalAccessTokens, RING_PROVIDER, RevokeScope, SharedAuthStore, StatefulAuthConfig,
    StoredAuthSession, StoredTotp, TOTP_STEP_SECONDS, TWO_FACTOR_QUOTA, TokenScope, TotpError,
    TotpSecret, TwoFactorAccounts, TwoFactorLogin, UnavailableCause, argon2, hash_recovery_code,
    install_crypto_provider, jsonwebtoken, login_url, matches_recovery_code, recovery_codes,
    return_path,
};
pub use kxed_plugins::auth::{
    AppAuthzManifest, AppRoleManifestMaterializer, AppRoleMaterializeConfig,
    AuthSessionsPatVerifier, AuthSyncConfig, AuthSyncHub, AuthSyncMode, AuthSyncSpoke,
    AuthzAuditSink, AuthzDeltaSnapshot, AuthzInvalidationEvent, AuthzInvalidationFailure,
    AuthzInvalidationReport, CedarAuthorizer, DeactivatePrincipalReport, EntityStatus, EntityStore,
    HubPatVerifier, MANIFEST_ENTITY_TYPE, MAX_MANIFEST_BYTES, MESH_METHOD_MANIFEST_STATUS,
    MESH_METHOD_VERIFY_PAT, ManifestMaterializer, ManifestStatusRequest, ManifestStatusResponse,
    MemoryAuthzAuditSink, MemoryEntityStore, PullDeltaRequest, RegisterManifestAck,
    RegisterManifestOpen, RoleTemplateManifest, SpokeManifestStatus, StoreDelta, StoredEdge,
    StoredEntity, StoredManifest, StoredPolicy, StoredPolicyTemplate, StoredTemplateLink,
    SubjectActiveCheck, TokenAbilityMap, TracingAuthzAuditSink, VerifyPatRequest,
    VerifyPatResponse, authn, engine, parse_bearer_header, sync,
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
pub use kxed_plugins::auth::{AuthTables, SqlAuthStore, sea_orm};
#[cfg(feature = "auth-passkey")]
pub use kxed_plugins::auth::{
    DEFAULT_PASSKEYS_TABLE, MAX_PASSKEY_NAME_CHARS, MAX_PASSKEYS_PER_SUBJECT, MemoryPasskeyStore,
    PasskeyConfig, PasskeyConfigError, PasskeyCredential, PasskeyStore, PasskeyStoreError,
    PasskeyTables, SharedPasskeyStore, is_valid_passkey_name, user_uuid_for_subject,
};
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
pub use kxed_plugins::auth::{oauth_migrations, oauth_migrations_with_tables};
