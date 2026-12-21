//! 身份标准路由基础 DTO（认证、会话、账户中心与路由槽位枚举）。

mod factor_dto;

pub use factor_dto::*;

use crate::identity::compat::UtcTimestamp;
use crate::identity::config::DeleteMode;
use crate::identity::model::{
    snowflake_str, IdentityType, SessionKind, UserIdentityView, UserSessionView, UserView,
};
use serde::{Deserialize, Serialize};

pub(crate) use super::http::{issued_session_response, no_store_json};

/// 标准路由槽位枚举，用于 `.override_route(slot, handler)` 单点覆写任意默认端点。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RouteSlot {
    Register,
    Login,
    Logout,
    LogoutAll,
    Guest,
    GuestUpgrade,
    MfaVerify,
    RequiredActionComplete,
    SessionTicket,
    SessionExchange,
    SessionCurrent,
    Me,
    MeProfile,
    PasswordChange,
    PasswordReset,
    IdentitiesBind,
    IdentitiesUnbind,
    IdentitiesPrimary,
    SessionsList,
    SessionRevoke,
    AccountDelete,
    AccountExport,
    TotpBegin,
    TotpConfirm,
    TotpDisable,
    TotpRecoveryCodes,
    PasskeyRegister,
    PasskeyLogin,
    OtpSend,
    OtpVerify,
    OAuthStart,
    OAuthCallback,
    ApiKeys,
    ApiKeyDelete,
    PinSet,
    PinVerify,
    RecentAuthConfirm,
    TenantsList,
    TenantsSwitch,
    TenantInvitations,
    InvitationsAccept,
}

#[derive(Debug, Deserialize)]
pub struct RegisterDto {
    pub identity_type: IdentityType,
    pub identifier: String,
    pub password: Option<String>,
    pub display_name: Option<String>,
    pub scope_override: Option<String>,
    pub preferred_locale: Option<String>,
    pub timezone: Option<String>,
    #[serde(default)]
    pub verified: bool,
    pub captcha_token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LoginDto {
    pub identity_type: IdentityType,
    pub identifier: String,
    pub password: String,
    pub scope_override: Option<String>,
    pub session_kind: Option<SessionKind>,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub tenant_id: Option<String>,
    pub captcha_token: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AuthSessionResponse {
    pub user: UserView,
    pub session: UserSessionView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LoginChallengeResponse {
    pub status: &'static str,
    pub challenge_token: String,
    #[serde(with = "snowflake_str")]
    pub user_id: i64,
    pub required_actions: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct GuestCreateDto {
    pub preferred_locale: Option<String>,
    pub captcha_token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct GuestUpgradeDto {
    pub identity_type: IdentityType,
    pub identifier: String,
    pub password: Option<String>,
    pub scope_override: Option<String>,
    pub verified_source: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct MfaVerifyDto {
    pub challenge_token: String,
    pub code: String,
}

#[derive(Debug, Deserialize)]
pub struct CompleteRequiredActionDto {
    pub challenge_token: String,
    pub new_password: Option<String>,
    pub totp_code: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct IssueTicketDto {
    pub audience: String,
}

#[derive(Debug, Serialize)]
pub struct IssuedTicketResponse {
    pub ticket: String,
    pub expires_at: UtcTimestamp,
}

#[derive(Debug, Deserialize)]
pub struct ExchangeTicketDto {
    pub ticket: String,
    pub audience: String,
    pub session_kind: Option<SessionKind>,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MeResponse {
    pub user: UserView,
    pub identities: Vec<UserIdentityView>,
    pub has_password: bool,
    pub is_must_rotate_password: bool,
    pub totp_enabled: bool,
    pub passkey_count: usize,
    pub withdrawal_pin_enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateProfileDto {
    pub preferred_locale: Option<Option<String>>,
    pub timezone: Option<Option<String>>,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordDto {
    pub current_password: String,
    pub new_password: String,
    #[serde(default)]
    pub keep_current_session: bool,
}

#[derive(Debug, Deserialize)]
pub struct ResetPasswordDto {
    pub identity_type: IdentityType,
    pub identifier: String,
    pub scope_override: Option<String>,
    pub otp_code: String,
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct BindIdentityDto {
    pub identity_type: IdentityType,
    pub identifier: String,
    pub scope_override: Option<String>,
    #[serde(default)]
    pub set_primary: bool,
    pub verified_source: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UnbindIdentityDto {
    pub identity_id: String,
}

#[derive(Debug, Deserialize)]
pub struct SetPrimaryIdentityDto {
    pub identity_id: String,
}

#[derive(Debug, Deserialize)]
pub struct DeleteAccountDto {
    pub mode: Option<DeleteMode>,
    pub reason: Option<String>,
}
