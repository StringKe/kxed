mod actor;
mod admin;
mod admin_ref;
mod guard_binding;
mod lifecycle;
mod membership_hook;
mod model;
mod names;
mod password;
pub mod primitives;
mod resources;
mod service;
mod shared;
mod sort;
mod tenancy;
mod tokens;
mod totp;

pub use crate::sdui::{AccountForm, AccountInput, AccountNavItem, AccountPage};
pub use actor::FlyActor;
pub use admin::{
    AccountAdmin, AccountRecord, MemberListSort, MemberRecord, MemberSortColumn, NewAccount,
    TenantListSort, TenantSortColumn, TotpRekey, UserListSort, UserSortColumn,
};
pub use admin_ref::AccountAdminRef;
pub use guard_binding::GuardBinding;
pub use lifecycle::{AccountLifecycleEvent, AccountLifecycleSink};
pub use membership_hook::{MembershipChange, MembershipSyncHook};
pub use model::{
    AccountCompliance, AccountError, AccountIdentifier, AccountLogin, AccountPrincipal,
    AccountProfile, AccountTenant, LoginFieldConfig, PendingTotp,
};
pub use names::{
    MAX_ACCOUNT_NAME_CHARS, account_id, decode_totp_secret, is_valid_account_name,
    is_valid_tenant_id,
};
pub use primitives::{
    MAX_PASSWORD_BYTES, MIN_PASSWORD_CHARS, PasswordHasher, PasswordParams, RECOVERY_CODE_BYTES,
    RECOVERY_CODES, RECOVERY_SALT_BYTES, RecoveryCodeEntry, SECURITY_STAMP_BYTES, STEP_SECONDS,
    SecurityStamp, TOTP_SECRET_BYTES, TotpEngine, TotpSealer, default_password_concurrency,
    totp_code,
};
pub use resources::{
    MemberRoleOptions, MembersResource, MembersWithRoles, TenantsResource, UsersResource,
};
pub use service::{AccountService, cap_tenants};
pub use shared::SharedAccountService;
pub use sort::{
    decode_member_cursor, decode_tenant_name_cursor, encode_pair_cursor, parse_id_cursor,
};
pub use tenancy::{DEFAULT_TENANT, DEFAULT_TENANT_NAME, Tenancy};
/// 账户中心登录设备与活跃会话管理页样式。
pub const ACCOUNT_SESSIONS_STYLE: crate::Style = crate::style!(file: "assets/account-sessions.css");
pub use tokens::{
    ACTION_ASK_REVOKE, ACTION_CANCEL_REVOKE, ACTION_CONFIRM_REVOKE, ACTION_DISMISS_TOKEN,
    ACTION_ISSUE, ACTION_RETRY, API_TOKEN_EXPIRY_PRESETS, API_TOKENS_STYLE, AbilityOption,
    ApiTokenError, ApiTokenService, ApiTokenSummary, ApiTokensPage, IssueApiTokenRequest,
    IssuedApiToken, MAX_API_TOKEN_ABILITIES, MAX_API_TOKEN_DAYS, MAX_API_TOKEN_NAME_BYTES,
    MAX_API_TOKEN_NAME_CHARS, McpEndpoint, McpGuideConfig, SharedApiTokenService, expiry_choices,
    is_valid_ability_code, is_valid_api_token_name, render_mcp_guide, validate_ability_catalog,
    validate_issue_request,
};
