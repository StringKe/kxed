//! 各认证因子策略定义（密码、TOTP、Passkey、OTP、OAuth/Telegram、PAT/API Key 与提现 PIN）。

use crate::identity::error::IdentityError;
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

/// 密码复杂度与 Argon2id 工作边界策略。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordPolicy {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_min_pwd_len")]
    pub min_length: usize,
    #[serde(default = "default_max_pwd_bytes")]
    pub max_bytes: usize,
    #[serde(default)]
    pub require_uppercase: bool,
    #[serde(default)]
    pub require_lowercase: bool,
    #[serde(default)]
    pub require_digit: bool,
    #[serde(default)]
    pub require_symbol: bool,
    #[serde(default = "default_argon2_m")]
    pub argon2_memory_kib: u32,
    #[serde(default = "default_argon2_t")]
    pub argon2_iterations: u32,
    #[serde(default = "default_argon2_p")]
    pub argon2_parallelism: u32,
}

fn default_min_pwd_len() -> usize {
    8
}
fn default_max_pwd_bytes() -> usize {
    1024
}
fn default_argon2_m() -> u32 {
    19_456
}
fn default_argon2_t() -> u32 {
    2
}
fn default_argon2_p() -> u32 {
    1
}

impl Default for PasswordPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            min_length: default_min_pwd_len(),
            max_bytes: default_max_pwd_bytes(),
            require_uppercase: false,
            require_lowercase: false,
            require_digit: false,
            require_symbol: false,
            argon2_memory_kib: default_argon2_m(),
            argon2_iterations: default_argon2_t(),
            argon2_parallelism: default_argon2_p(),
        }
    }
}

impl PasswordPolicy {
    /// 校验明文密码是否符合长度、字节上限与字符集要求。
    pub fn check(&self, raw: &str) -> Result<(), IdentityError> {
        if !self.enabled {
            return Err(IdentityError::FeatureDisabled("password".to_owned()));
        }
        let violation = |reason: String| IdentityError::PasswordPolicyViolation {
            min_length: self.min_length,
            reason,
        };
        if raw.len() > self.max_bytes {
            return Err(violation(format!(
                "password exceeds max {} bytes",
                self.max_bytes
            )));
        }
        if raw.chars().count() < self.min_length {
            return Err(violation(format!(
                "password must be at least {} characters",
                self.min_length
            )));
        }
        if self.require_uppercase && !raw.chars().any(char::is_uppercase) {
            return Err(violation(
                "password must contain an uppercase letter".to_owned(),
            ));
        }
        if self.require_lowercase && !raw.chars().any(char::is_lowercase) {
            return Err(violation(
                "password must contain a lowercase letter".to_owned(),
            ));
        }
        if self.require_digit && !raw.chars().any(|c| c.is_ascii_digit()) {
            return Err(violation("password must contain a digit".to_owned()));
        }
        if self.require_symbol && !raw.chars().any(|c| !c.is_alphanumeric()) {
            return Err(violation("password must contain a symbol".to_owned()));
        }
        Ok(())
    }
}

/// TOTP 与恢复码策略配置。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TotpRuleConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_issuer")]
    pub issuer: String,
    #[serde(default = "default_recovery_count")]
    pub recovery_code_count: usize,
    #[serde(default = "default_pending_secs")]
    pub pending_ttl_secs: u64,
    #[serde(default)]
    pub required_for_roles: Vec<String>,
}

fn default_issuer() -> String {
    "kxed".to_owned()
}
fn default_recovery_count() -> usize {
    8
}
fn default_pending_secs() -> u64 {
    600
}

impl Default for TotpRuleConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            issuer: default_issuer(),
            recovery_code_count: default_recovery_count(),
            pending_ttl_secs: default_pending_secs(),
            required_for_roles: Vec::new(),
        }
    }
}

/// Passkey（WebAuthn / FIDO2）策略配置。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyRuleConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_max_passkeys")]
    pub max_per_user: usize,
    #[serde(default = "default_challenge_ttl")]
    pub challenge_ttl_secs: u64,
}

fn default_max_passkeys() -> usize {
    32
}
fn default_challenge_ttl() -> u64 {
    300
}

impl Default for PasskeyRuleConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_per_user: default_max_passkeys(),
            challenge_ttl_secs: default_challenge_ttl(),
        }
    }
}

/// OTP / 魔法链接策略配置。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtpRuleConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_otp_ttl")]
    pub ttl_secs: u64,
    #[serde(default = "default_otp_cooldown")]
    pub cooldown_secs: u64,
}

fn default_otp_ttl() -> u64 {
    300
}
fn default_otp_cooldown() -> u64 {
    60
}

impl Default for OtpRuleConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            ttl_secs: default_otp_ttl(),
            cooldown_secs: default_otp_cooldown(),
        }
    }
}

/// OAuth / OIDC / Telegram 登录策略配置。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthRuleConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub enforce_login_csrf_cookie: bool,
    #[serde(default = "default_oauth_state_ttl")]
    pub state_ttl_secs: u64,
    #[serde(default = "default_tg_max_age")]
    pub telegram_max_age_secs: u64,
}

fn default_oauth_state_ttl() -> u64 {
    600
}
fn default_tg_max_age() -> u64 {
    300
}

impl Default for OAuthRuleConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            enforce_login_csrf_cookie: true,
            state_ttl_secs: default_oauth_state_ttl(),
            telegram_max_age_secs: default_tg_max_age(),
        }
    }
}

/// PAT / 个人与服务 API Key 策略（到期上限强制 `<= 90` 天）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyPolicy {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub issuance_paused: bool,
    #[serde(default = "default_max_api_key_days")]
    pub max_ttl_days: u64,
    #[serde(default = "default_max_keys_per_user")]
    pub max_active_per_user: usize,
    #[serde(default = "default_token_prefix")]
    pub token_prefix: String,
    #[serde(default)]
    pub allowed_abilities: Vec<String>,
}

fn default_max_api_key_days() -> u64 {
    90
}
fn default_max_keys_per_user() -> usize {
    20
}
fn default_token_prefix() -> String {
    "kx_pat_".to_owned()
}

impl Default for ApiKeyPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            issuance_paused: false,
            max_ttl_days: default_max_api_key_days(),
            max_active_per_user: default_max_keys_per_user(),
            token_prefix: default_token_prefix(),
            allowed_abilities: Vec::new(),
        }
    }
}

/// 提现 / 交易 PIN 策略配置。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawalPinPolicy {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_pin_digits")]
    pub digits: usize,
    #[serde(default = "default_pin_max_failures")]
    pub max_failures: u32,
}

fn default_pin_digits() -> usize {
    6
}
fn default_pin_max_failures() -> u32 {
    5
}

impl Default for WithdrawalPinPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            digits: default_pin_digits(),
            max_failures: default_pin_max_failures(),
        }
    }
}

/// 认证因子策略总集。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialRules {
    #[serde(default)]
    pub password: PasswordPolicy,
    #[serde(default)]
    pub totp: TotpRuleConfig,
    #[serde(default)]
    pub passkey: PasskeyRuleConfig,
    #[serde(default)]
    pub otp: OtpRuleConfig,
    #[serde(default)]
    pub oauth: OAuthRuleConfig,
    #[serde(default)]
    pub api_key: ApiKeyPolicy,
    #[serde(default)]
    pub withdrawal_pin: WithdrawalPinPolicy,
}

impl CredentialRules {
    pub fn validate(&self) -> Result<(), IdentityError> {
        if self.password.min_length == 0 || self.password.min_length > self.password.max_bytes {
            return Err(IdentityError::Configuration(
                "password min_length must be 1..=max_bytes".to_owned(),
            ));
        }
        if self.api_key.max_ttl_days == 0 || self.api_key.max_ttl_days > 90 {
            return Err(IdentityError::Configuration(
                "api_key.max_ttl_days must be 1..=90".to_owned(),
            ));
        }
        if self.passkey.max_per_user == 0 || self.passkey.max_per_user > 32 {
            return Err(IdentityError::Configuration(
                "passkey.max_per_user must be 1..=32".to_owned(),
            ));
        }
        let pin = &self.withdrawal_pin;
        if !(4..=12).contains(&pin.digits) || pin.max_failures == 0 {
            return Err(IdentityError::Configuration(
                "withdrawal_pin.digits must be 4..=12 and max_failures at least 1".to_owned(),
            ));
        }
        Ok(())
    }
}
