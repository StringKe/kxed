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
#[cfg(feature = "mesh")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh")))]
pub use kxed_plugins::auth::map_mesh_pat_error;
#[cfg(feature = "auth-otp")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-otp")))]
pub use kxed_plugins::auth::otp;
#[cfg(feature = "auth-oauth-provider")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth-provider")))]
pub use kxed_plugins::auth::provider;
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
#[cfg_attr(
    docsrs,
    doc(cfg(all(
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
    )))
)]
pub use kxed_plugins::auth::SqlPasskeyStore;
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
pub use kxed_plugins::auth::{
    authn, engine, parse_bearer_header, sync, AppAuthzManifest, AppRoleManifestMaterializer,
    AppRoleMaterializeConfig, AuthSessionsPatVerifier, AuthSyncConfig, AuthSyncHub, AuthSyncMode,
    AuthSyncSpoke, AuthzAuditSink, AuthzDeltaSnapshot, AuthzInvalidationEvent, CedarAuthorizer,
    DeactivatePrincipalReport, EntityStatus, EntityStore, HubPatVerifier, ManifestMaterializer,
    ManifestStatusRequest, ManifestStatusResponse, MemoryAuthzAuditSink, MemoryEntityStore,
    PullDeltaRequest, RegisterManifestAck, RegisterManifestOpen, RoleTemplateManifest,
    SpokeManifestStatus, StoreDelta, StoredEdge, StoredEntity, StoredManifest, StoredPolicy,
    StoredPolicyTemplate, StoredTemplateLink, SubjectActiveCheck, TokenAbilityMap,
    TracingAuthzAuditSink, VerifyPatRequest, VerifyPatResponse, MANIFEST_ENTITY_TYPE,
    MAX_MANIFEST_BYTES, MESH_METHOD_MANIFEST_STATUS, MESH_METHOD_VERIFY_PAT,
};
#[cfg(feature = "auth-oauth")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth")))]
pub use kxed_plugins::auth::{
    can_auto_link_by_email, generate_apple_client_secret, generate_apple_client_secret_at,
    parse_apple_form_post_user, pkce_s256_challenge, resolve_email_match, verify_telegram_login,
    verify_telegram_mini_app_data, verify_telegram_mini_app_init_data, AppleClientSecretConfig,
    AppleFormPostUser, AppleUserName, CacheOAuthStateStore, JwksCache, MemoryOAuthIdentityStore,
    OAuthAuthorizationOptions, OAuthAuthorizationStart, OAuthClient, OAuthClientConfig,
    OAuthEmailMatch, OAuthError, OAuthIdentityLink, OAuthIdentityProfile, OAuthIdentityStore,
    OAuthPendingState, OAuthProviderConfig, OAuthStateStore, OAuthStoredState, OAuthTables,
    OAuthTokenResponse, OAuthUserInfo, OidcClaims, OidcDiscoveryDocument, TelegramLoginPayload,
    TelegramMiniAppData, TelegramMiniAppUser, APPLE_ISSUER, DEFAULT_APPLE_CLIENT_SECRET_LIFETIME,
    DEFAULT_CLOCK_SKEW, DEFAULT_DISCOVERY_TTL, DEFAULT_JWKS_MIN_REFRESH_INTERVAL, DEFAULT_JWKS_TTL,
    DEFAULT_OAUTH_STATE_KEY_PREFIX, DEFAULT_OAUTH_USED_TTL, DEFAULT_STATE_LIFETIME,
    MAX_APPLE_CLIENT_SECRET_LIFETIME, OAUTH_IDENTITIES_TABLE, TELEGRAM_MAX_FUTURE_SKEW,
};
#[cfg(feature = "auth-passkey")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-passkey")))]
pub use kxed_plugins::auth::{
    is_valid_passkey_name, user_uuid_for_subject, MemoryPasskeyStore, PasskeyConfig,
    PasskeyConfigError, PasskeyCredential, PasskeyStore, PasskeyStoreError, PasskeyTables,
    SharedPasskeyStore, DEFAULT_PASSKEYS_TABLE, MAX_PASSKEYS_PER_SUBJECT, MAX_PASSKEY_NAME_CHARS,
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
pub use kxed_plugins::auth::{oauth_migrations, oauth_migrations_with_tables};
pub use kxed_plugins::auth::{
    require_recent_auth, AuthEvent, AuthObserver, AuthRateLimiter, AuthRateQuotas, PasswordCheck,
    RecentAuth, RequireRecentAuth, RequireRecentAuthService, TotpAccounts, TotpEnrollment,
    TotpSetup, AUTH_IDENTIFIER_QUOTA, AUTH_IDENTIFIER_SOURCE_QUOTA, AUTH_SOURCE_QUOTA,
    PASSWORD_CONFIRMATION_QUOTA, RECENT_AUTH_HEADER, RECENT_AUTH_LIFETIME, RECENT_AUTH_QUOTA,
    RECENT_AUTH_SESSION_KEY, RECOVERY_CODE_COUNT, TOTP_SETUP_LIFETIME,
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
pub use kxed_plugins::auth::{sea_orm, AuthTables, SqlAuthStore};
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
    AuthzAuditRow, AuthzTables, SqlAuthzAuditSink, SqlEntityStore, AUTHZ_AUDIT_LOG_TABLE,
    AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE, AUTH_MANIFESTS_TABLE, AUTH_POLICIES_TABLE,
    AUTH_POLICY_TEMPLATES_TABLE, AUTH_TEMPLATE_LINKS_TABLE,
};
