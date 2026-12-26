//! 四表统一身份底座（`kxed::plugins::identity`）：主体、标识、凭据与会话全闭环插件。

pub mod adapters;
pub mod cli;
pub mod compat;
pub mod config;
pub mod error;
pub mod events;
pub mod factors;
pub mod hooks;
pub mod metrics;
pub mod middleware;
#[cfg(feature = "seaorm")]
pub mod migrate;
pub mod model;
pub mod normalize;
pub mod plugin;
pub mod public_id;
pub mod routes;
pub mod service;
pub mod store;
pub mod tenancy;
pub(crate) mod turn_cache;
pub mod types;

#[cfg(test)]
pub(crate) mod tests;

#[cfg(feature = "auth-sync")]
pub use adapters::IdentityHubPatVerifier;
#[cfg(feature = "rpc-jsonrpc")]
pub use adapters::IdentityJsonRpcAuthenticator;
#[cfg(feature = "rpc-mcp")]
pub use adapters::IdentityMcpAuthenticator;
pub use adapters::{CedarIdentitySubscriber, CedarPrincipalChange, IdentityAuthValidator};
#[cfg(feature = "livecell-fly")]
pub use adapters::{FlyIdentityAdapter, IdentityApiTokenService};
#[cfg(feature = "auth-oauth-provider")]
pub use adapters::{IdentityOAuthSubjectSource, IdentityOidcSubjects};
pub use middleware::{
    AuthSession, CurrentIdentity, IdentitySessionExtractor, IdentitySessionMiddleware,
    IdentitySessionMode,
};
#[cfg(feature = "settings")]
pub use plugin::sync_runtime_overrides_from_settings;
pub use plugin::{IdentityBackend, IdentityCapability, IdentityPlugin, apply_runtime_overrides};
pub use routes::{IdentityRoutes, RouteSlot};

pub use cli::{BootstrapAdminOutput, IdentityCliOps, IdentityDryRunReport};
pub use compat::{AuditActorStamp, BlindIndexRing, UtcTimestamp};
pub use config::{
    ApiKeyPolicy, AppSessionConfig, CookiePolicy, CookieSameSite, CredentialRules, DeleteMode,
    ErasurePolicy, GuestSessionConfig, IdentityBackendKind, IdentityConfig, IdentityPolicy,
    IdentityRule, OAuthRuleConfig, OtpRuleConfig, OverflowPolicy, PasskeyRealmConfig,
    PasskeyRuleConfig, PasswordPolicy, ReRegistrationPolicy, RealmConfig, RuntimePolicyOverrides,
    ScopeRule, SessionPolicy, SessionTransport, TotpRuleConfig, WebSessionConfig,
    WithdrawalPinPolicy,
};
pub use error::IdentityError;
pub use events::{IdentityEvent, IdentityEventBus, PendingEvents};
pub use hooks::{
    AuthActionKind, IdentityHooks, NoopIdentityHooks, RiskCtx, RiskDecision, SharedIdentityHooks,
};
pub use metrics::{IdentityMetrics, IdentityMetricsSnapshot};
pub use model::{
    ApiKeyMeta, AuthEventRecord, ChallengeTokenPayload, CredentialStatus, CredentialType,
    IdentityStatus, IdentityType, MembershipRecord, MembershipStatus, PasskeyMeta, RequiredAction,
    SessionKind, SessionTicket, SessionWithUser, TenantInvitationRecord, TenantInvitationStatus,
    TenantRecord, TenantStatus, TotpMeta, User, UserCredential, UserCredentialView, UserIdentity,
    UserIdentityView, UserKind, UserMergeRecord, UserPrivacySnapshot, UserSession, UserSessionView,
    UserStatus, UserView,
};
pub use normalize::{
    NormalizedIdentifier, mask_identifier, normalize_display_name, normalize_identifier,
    validate_iana_timezone, validate_locale_tag,
};
pub use public_id::{
    PrefixedRandomGenerator, PublicIdGenerator, RandomDigitsGenerator, SequentialGenerator,
};
pub use service::{IdentityHandle, IdentityRateLimiter, IdentityService, SessionReadCache};
#[cfg(feature = "seaorm")]
pub use store::SqlIdentityStore;
pub use store::{
    IdentityStore, IdentityTables, MemoryIdentityStore, PageResult, SharedIdentityStore,
    TenancyStore, TenantSortBy, UserSortBy, is_tenant_active,
};
pub use tenancy::{IssuedTenantInvitation, TenancyService};
pub use types::{
    AutoPasswordLoginRequest, BindIdentityRequest, DeleteAccountRequest, ImportUserRequest,
    IssueApiKeyRequest, IssueSessionOptions, IssuedApiKey, IssuedSession, LoginOutcome,
    PasswordLoginRequest, RebindIdentityRequest, RegisterRequest, RekeyReport,
    ReopenAccountRequest, TotpEnrollmentOutput, TxOutput, UserAccountSummary, VerifiedApiKey,
};
