//! 敏感操作前的近期重认证原语：确认令牌由 `app.key` 签名并绑定 `guard`、`subject`、当前登录凭据标识与重认证因子（如 `password`、`otp`、`oauth`、`fund_password`），无需额外持久化状态。

mod layer;

pub use layer::{require_recent_auth, RequireRecentAuth, RequireRecentAuthService};

use crate::auth::PasswordVerifier;
use crate::security::{RateLimiter, RateQuota};
use kxed_core::crypto::{AppCtxCrypto, Signer};
use kxed_core::{AppCtx, AppErr, Identity, SecretString, StatusCode};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

/// 客户端带确认 token 的请求头。
pub const RECENT_AUTH_HEADER: &str = kxed_runtime::procedure::CONFIRMATION_HEADER;

/// 表单应用把确认 token 存进 session 的键；请求头缺失时 layer 读它。
pub const RECENT_AUTH_SESSION_KEY: &str = "kxed.auth.password_confirmation";

/// 确认 token 自身的有效期；`max_age` 更短时以 `max_age` 为准。
pub const RECENT_AUTH_LIFETIME: Duration = Duration::from_secs(3 * 60 * 60);

/// 确认密码按账户计数的额度：300 秒内 5 次，确认成功即清零，满额返回 429 `rate_limited`。
pub const PASSWORD_CONFIRMATION_QUOTA: RateQuota =
    RateQuota::per("auth-password-confirmation", 5, Duration::from_secs(300), 5);

/// 近期重认证按主体与因子计数的通用额度，与 [`PASSWORD_CONFIRMATION_QUOTA`] 相同：300 秒内 5 次，确认成功即清零，满额返回 429 `rate_limited`。
pub const RECENT_AUTH_QUOTA: RateQuota = PASSWORD_CONFIRMATION_QUOTA;

const PURPOSE: &str = "auth password confirmation";
const DEFAULT_FACTOR: &str = "password";
const MAX_FACTOR_BYTES: usize = 64;

fn default_factor() -> String {
    DEFAULT_FACTOR.to_owned()
}

#[derive(Serialize, Deserialize)]
struct Confirmation {
    guard: String,
    subject: String,
    credential: Credential,
    confirmed_at: u64,
    #[serde(default = "default_factor")]
    factor: String,
}

/// 区分同一账户两次登录的凭据：有认证记录时是记录 id；JWT 没有记录，取 `jti`，没有 `jti` 时取到期时刻（整秒）。
#[derive(PartialEq, Serialize, Deserialize)]
enum Credential {
    Session(String),
    Expires(u64),
    Token(String),
}

impl Credential {
    fn of(identity: &Identity) -> Option<Self> {
        if let Some(session) = identity.auth_session() {
            return Some(Self::Session(session.to_owned()));
        }
        if let Some(id) = identity.credential_id() {
            return Some(Self::Token(id.to_owned()));
        }
        let expires = identity.expires_at()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self::Expires(expires.as_secs()))
    }
}

/// 敏感操作的近期重认证签发与校验服务，由 `ctx.recent_auth()?` 获取；支持密码、OTP、OAuth、Passkey 或自定义二级凭证等任意因子。
#[derive(Clone)]
pub struct RecentAuth {
    signer: Signer,
    limiter: RateLimiter,
    passwords: Option<Arc<PasswordVerifier>>,
}

impl RecentAuth {
    /// 构造支持密码与自定义因子的近期重认证服务。
    pub fn new(signer: Signer, limiter: RateLimiter, passwords: Arc<PasswordVerifier>) -> Self {
        Self {
            signer,
            limiter,
            passwords: Some(passwords),
        }
    }

    /// 构造不依赖密码校验器的近期重认证服务，适用于纯 OTP、OAuth、Passkey 或自定义凭证场景。
    pub fn without_password(signer: Signer, limiter: RateLimiter) -> Self {
        Self {
            signer,
            limiter,
            passwords: None,
        }
    }

    /// 业务完成任意可信重认证（如 OTP、TOTP、OAuth `max_age=0` 重登、Passkey、资金密码）后，直接签发绑定 `(guard, subject, credential, factor)` 的短期确认令牌。
    /// `factor` 须为 1..=64 字节 ASCII `[a-z0-9_.-]`（非法返 400 `auth_invalid_factor`）；身份缺少认证记录、凭据 ID 及到期时刻时返 500 `auth_password_confirmation_unsupported`。
    pub fn issue(&self, identity: &Identity, factor: &str) -> Result<String, AppErr> {
        validate_factor(factor)?;
        let credential = Credential::of(identity).ok_or_else(unbound)?;
        let confirmation = Confirmation {
            guard: identity.guard().as_str().to_owned(),
            subject: identity.subject().to_owned(),
            credential,
            confirmed_at: unix_secs(),
            factor: factor.to_owned(),
        };
        Ok(self
            .signer
            .sign_token(PURPOSE, &confirmation, RECENT_AUTH_LIFETIME)?)
    }

    /// 通过自定义异步校验闭包完成近期重认证并签发确认令牌：按 `guard:subject:factor` 计 [`RECENT_AUTH_QUOTA`]（超限 429 `rate_limited`），校验返回 `Ok(false)` 时返 422 `invalid_reauth_proof`（自定义 `Err` 原样透传），成功后自动清零失败计数并调用 [`Self::issue`] 签发令牌。
    pub async fn confirm_with<F, Fut>(
        &self,
        identity: &Identity,
        factor: &str,
        verify: F,
    ) -> Result<String, AppErr>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<bool, AppErr>> + Send,
    {
        validate_factor(factor)?;
        let _ = Credential::of(identity).ok_or_else(unbound)?;
        let limit_key = format!(
            "{}:{}:{factor}",
            identity.guard().as_str(),
            identity.subject()
        );
        self.limiter.check(&RECENT_AUTH_QUOTA, &limit_key).await?;
        if !verify().await? {
            return Err(AppErr::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "reauthentication proof is invalid",
            )
            .with_code("invalid_reauth_proof"));
        }
        if let Err(error) = self.limiter.clear(&RECENT_AUTH_QUOTA, &limit_key).await {
            tracing::warn!(%error, factor, "recent authentication failure count was not cleared");
        }
        self.issue(identity, factor)
    }

    /// 重新核验当前身份的密码并签发确认令牌：按 `guard:subject` 计 [`PASSWORD_CONFIRMATION_QUOTA`]（超限 429 `rate_limited`），密码错误返回 422 `invalid_password`；身份缺少认证记录、凭据 ID 及到期时刻时返回 500 `auth_password_confirmation_unsupported`。
    pub async fn confirm(
        &self,
        identity: &Identity,
        password: SecretString,
        stored: String,
    ) -> Result<String, AppErr> {
        let passwords = self
            .passwords
            .as_ref()
            .ok_or_else(password_verifier_missing)?;
        let _ = Credential::of(identity).ok_or_else(unbound)?;
        let limit_key = format!("{}:{}", identity.guard().as_str(), identity.subject());
        self.limiter
            .check(&PASSWORD_CONFIRMATION_QUOTA, &limit_key)
            .await?;
        if !passwords.verify(password, stored).await? {
            return Err(
                AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "password is incorrect")
                    .with_code("invalid_password"),
            );
        }
        if let Err(error) = self
            .limiter
            .clear(&PASSWORD_CONFIRMATION_QUOTA, &limit_key)
            .await
        {
            tracing::warn!(%error, "password confirmation failure count was not cleared");
        }
        self.issue(identity, DEFAULT_FACTOR)
    }

    /// 校验确认令牌归属当前身份及同一次登录凭据、距今未超过 `max_age`，并在 `allowed_factors` 非空时要求因子命中白名单；通过返回命中的因子名，否则返回 403 `auth_password_confirmation_required`。
    pub fn check_factor(
        &self,
        identity: &Identity,
        token: Option<&str>,
        max_age: Duration,
        allowed_factors: &[&str],
    ) -> Result<String, AppErr> {
        check_factor(&self.signer, identity, token, max_age, allowed_factors)
    }

    /// 校验确认令牌归属当前身份及同一次登录凭据，且确认时刻距今未超过 `max_age`（允许任意合法重认证因子）；缺失、篡改、超时或凭据不符均返回 403 `auth_password_confirmation_required`。
    pub fn check(
        &self,
        identity: &Identity,
        token: Option<&str>,
        max_age: Duration,
    ) -> Result<(), AppErr> {
        check(&self.signer, identity, token, max_age)
    }
}

pub(crate) fn check(
    signer: &Signer,
    identity: &Identity,
    token: Option<&str>,
    max_age: Duration,
) -> Result<(), AppErr> {
    check_factor(signer, identity, token, max_age, &[]).map(drop)
}

fn check_factor(
    signer: &Signer,
    identity: &Identity,
    token: Option<&str>,
    max_age: Duration,
    allowed_factors: &[&str],
) -> Result<String, AppErr> {
    let confirmation: Confirmation = token
        .and_then(|token| signer.verify_token(PURPOSE, token).ok())
        .ok_or_else(auth_password_confirmation_required)?;
    let owned = confirmation.guard == identity.guard().as_str()
        && confirmation.subject == identity.subject()
        && Credential::of(identity).is_some_and(|credential| credential == confirmation.credential);
    let fresh = confirmation.confirmed_at.saturating_add(max_age.as_secs()) > unix_secs();
    let factor_ok = is_valid_factor(&confirmation.factor)
        && (allowed_factors.is_empty() || allowed_factors.contains(&confirmation.factor.as_str()));
    if owned && fresh && factor_ok {
        Ok(confirmation.factor)
    } else {
        Err(auth_password_confirmation_required())
    }
}

fn is_valid_factor(factor: &str) -> bool {
    !factor.is_empty()
        && factor.len() <= MAX_FACTOR_BYTES
        && factor
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-'))
}

fn validate_factor(factor: &str) -> Result<(), AppErr> {
    if is_valid_factor(factor) {
        return Ok(());
    }
    Err(AppErr::new(
        StatusCode::BAD_REQUEST,
        "reauthentication factor must be 1..=64 ASCII bytes matching [a-z0-9_.-]",
    )
    .with_code("auth_invalid_factor"))
}

fn auth_password_confirmation_required() -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, "password confirmation is required")
        .with_code("auth_password_confirmation_required")
}

fn unbound() -> AppErr {
    AppErr::wiring("identity has no authentication record, credential id or expiry to bind a password confirmation to")
        .with_code("auth_password_confirmation_unsupported")
}

fn password_verifier_missing() -> AppErr {
    AppErr::wiring(
        "password verification is not configured for RecentAuth; construct with RecentAuth::new or use confirm_with / issue",
    )
    .with_code("state_not_registered")
}

fn unix_secs() -> u64 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// procedure 属性 `recent_auth` 的判定，与路由 layer 同一份 token 校验。
pub(crate) struct ProcedureRecentAuth;

impl kxed_runtime::procedure::RecentAuthVerifier for ProcedureRecentAuth {
    fn verify(
        &self,
        ctx: &AppCtx,
        who: &Identity,
        confirmation: Option<&str>,
        max_age: Duration,
    ) -> Result<(), AppErr> {
        check(&ctx.signer()?, who, confirmation, max_age)
    }
}
