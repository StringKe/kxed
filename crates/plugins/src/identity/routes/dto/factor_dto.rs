//! 多因子认证（TOTP/Passkey/OTP/OAuth/API Key/PIN/近期复验）与多租户路由公开 DTO。

use crate::identity::compat::UtcTimestamp;
use crate::identity::factors::{
    OAuthProviderProfile, PasskeyFinishLoginInput, PasskeyFinishRegisterInput,
};
use crate::identity::model::{IdentityType, SessionKind, UserCredentialView, snowflake_str};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct TotpBeginDto {
    pub account_label: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TotpBeginResponse {
    #[serde(with = "snowflake_str")]
    pub credential_id: i64,
    pub secret_base32: String,
    pub otpauth_uri: String,
    pub recovery_codes: Vec<String>,
    pub expires_at: UtcTimestamp,
}

#[derive(Debug, Deserialize)]
pub struct TotpCodeDto {
    pub code: String,
}

#[derive(Debug, Deserialize)]
pub struct TotpDisableDto {
    pub code: String,
    #[serde(default)]
    pub keep_current_session: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum PasskeyRegisterDto {
    Start { state_json: String },
    Finish(PasskeyFinishRegisterInput),
}

#[derive(Debug, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum PasskeyLoginDto {
    Start {
        user_id: Option<String>,
    },
    Finish {
        #[serde(flatten)]
        input: PasskeyFinishLoginInput,
        session_kind: Option<SessionKind>,
        device_id: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
pub struct OtpSendDto {
    pub purpose: Option<String>,
    pub identity_type: IdentityType,
    pub identifier: String,
    pub scope_override: Option<String>,
    #[serde(default)]
    pub is_magic_link: bool,
    pub captcha_token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct OtpVerifyDto {
    pub identity_type: IdentityType,
    pub identifier: String,
    pub scope_override: Option<String>,
    pub code: String,
    #[serde(default = "default_true")]
    pub allow_auto_register: bool,
    pub device_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct OAuthStartQuery {
    pub scope_override: Option<String>,
    pub redirect_uri: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct OAuthCallbackDto {
    pub state: String,
    pub profile: OAuthProviderProfile,
    pub device_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateApiKeyDto {
    pub label: String,
    #[serde(default)]
    pub abilities: Vec<String>,
    pub tenant_id: Option<String>,
    pub ttl_days: Option<u64>,
    #[serde(default)]
    pub allowed_cidrs: Vec<String>,
    pub rate_limit_per_min: Option<u32>,
    #[serde(default)]
    pub on_behalf_of_allowed: bool,
}

#[derive(Debug, Serialize)]
pub struct IssuedApiKeyResponse {
    pub api_key: String,
    pub credential: UserCredentialView,
}

#[derive(Debug, Deserialize)]
pub struct PinDto {
    pub pin: String,
}

/// 近期验证的三种凭据，按 `password`、`totp_code`、`otp_code` 的顺序取第一个。
#[derive(Debug, Deserialize)]
pub struct RecentAuthConfirmDto {
    pub password: Option<String>,
    pub totp_code: Option<String>,
    /// 以 `recent_auth` 用途发到 `identity_id` 对应手机或邮箱的验证码，只用于没有密码和两步验证的账号。
    pub otp_code: Option<String>,
    pub identity_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SwitchTenantDto {
    pub tenant_id: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateInvitationDto {
    pub identity_type: IdentityType,
    pub identifier: String,
    pub role: String,
    pub ttl_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct AcceptInvitationDto {
    pub token: String,
}

fn default_true() -> bool {
    true
}
