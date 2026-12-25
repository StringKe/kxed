#[cfg(feature = "auth-sync")]
pub use kxed_plugins::identity::IdentityHubPatVerifier;
#[cfg(feature = "rpc-jsonrpc")]
pub use kxed_plugins::identity::IdentityJsonRpcAuthenticator;
#[cfg(feature = "rpc-mcp")]
pub use kxed_plugins::identity::IdentityMcpAuthenticator;
#[cfg(feature = "settings")]
pub use kxed_plugins::identity::sync_runtime_overrides_from_settings;
pub use kxed_plugins::identity::{
    ApiKeyMeta, ApiKeyPolicy, AppSessionConfig, AuditActorStamp, AuthActionKind, AuthEventRecord,
    AuthSession, AutoPasswordLoginRequest, BindIdentityRequest, BlindIndexRing,
    BootstrapAdminOutput, CedarIdentitySubscriber, CedarPrincipalChange, ChallengeTokenPayload,
    CookiePolicy, CookieSameSite, CredentialRules, CredentialStatus, CredentialType,
    CurrentIdentity, DeleteAccountRequest, DeleteMode, ErasurePolicy, GuestSessionConfig,
    IdentityAuthValidator, IdentityBackend, IdentityBackendKind, IdentityCapability,
    IdentityCliOps, IdentityConfig, IdentityDryRunReport, IdentityError, IdentityEvent,
    IdentityEventBus, IdentityHandle, IdentityHooks, IdentityMetrics, IdentityMetricsSnapshot,
    IdentityPlugin, IdentityPolicy, IdentityRateLimiter, IdentityRoutes, IdentityRule,
    IdentityService, IdentitySessionExtractor, IdentitySessionMiddleware, IdentitySessionMode,
    IdentitySessionService, IdentityStatus, IdentityStore, IdentityTables, IdentityType,
    ImportUserRequest, IssueApiKeyRequest, IssueSessionOptions, IssuedApiKey, IssuedSession,
    IssuedTenantInvitation, LoginOutcome, MembershipRecord, MembershipStatus, MemoryIdentityStore,
    NoopIdentityHooks, NormalizedIdentifier, OAuthRuleConfig, OtpRuleConfig, OverflowPolicy,
    PageResult, PasskeyMeta, PasskeyRealmConfig, PasskeyRuleConfig, PasswordLoginRequest,
    PasswordPolicy, PendingEvents, PrefixedRandomGenerator, PublicIdGenerator,
    RandomDigitsGenerator, ReRegistrationPolicy, RealmConfig, RebindIdentityRequest,
    RegisterRequest, RekeyReport, ReopenAccountRequest, RequiredAction, RiskCtx, RiskDecision,
    RouteSlot, RuntimePolicyOverrides, ScopeRule, SequentialGenerator, SessionKind, SessionPolicy,
    SessionReadCache, SessionTicket, SessionTransport, SessionWithUser, SharedIdentityHooks,
    SharedIdentityStore, TenancyService, TenancyStore, TenantInvitationRecord,
    TenantInvitationStatus, TenantRecord, TenantSortBy, TenantStatus, TotpEnrollmentOutput,
    TotpMeta, TotpRuleConfig, TxOutput, User, UserAccountSummary, UserCredential,
    UserCredentialView, UserIdentity, UserIdentityView, UserKind, UserMergeRecord,
    UserPrivacySnapshot, UserSession, UserSessionView, UserSortBy, UserStatus, UserView,
    UtcTimestamp, VerifiedApiKey, WebSessionConfig, WithdrawalPinPolicy, adapters,
    apply_runtime_overrides, cli, compat, config, error, events, factors, hooks, is_tenant_active,
    mask_identifier, metrics, middleware, model, normalize, normalize_display_name,
    normalize_identifier, plugin, public_id, routes, service, store, tenancy, types,
    validate_iana_timezone, validate_locale_tag,
};
#[cfg(feature = "livecell-fly")]
pub use kxed_plugins::identity::{FlyIdentityAdapter, IdentityApiTokenService};
#[cfg(feature = "auth-oauth-provider")]
pub use kxed_plugins::identity::{IdentityOAuthSubjectSource, IdentityOidcSubjects};
#[cfg(any(
    feature = "identity-sql",
    feature = "identity-sqlite",
    feature = "identity-postgres",
    feature = "identity-mysql",
    feature = "seaorm-sqlite",
    feature = "seaorm-postgres",
    feature = "seaorm-mysql"
))]
pub use kxed_plugins::identity::{SqlIdentityStore, migrate};
