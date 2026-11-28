//! TOTP 自助绑定管理：发起绑定、用首个验证码确认启用、停用两步验证以及重置恢复码。
//! 待确认的密钥保存在 `app.key` 签名的短期设置令牌中，确认通过前不写入账户表。

use super::totp::{hash_recovery_code, recovery_codes, TotpSecret};
use super::{admit_two_factor, unix_secs, TwoFactorAccounts, TWO_FACTOR_QUOTA};
use crate::auth::AuthError;
use crate::security::RateLimiter;
use kxed_core::crypto::Signer;
use kxed_core::{AppErr, GuardName, GuardNameError, Identity, StatusCode};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::Duration;

/// 发起 TOTP 绑定到提交首个验证码确认之间允许的最长间隔。
pub const TOTP_SETUP_LIFETIME: Duration = Duration::from_secs(600);

/// 启用 TOTP 或重置恢复码时一次签发的恢复码条数。
pub const RECOVERY_CODE_COUNT: usize = 8;

/// TOTP 启用、停用与恢复码替换的持久化契约；查询当前启用状态复用 [`TwoFactorAccounts::totp`]。
pub trait TotpAccounts: TwoFactorAccounts {
    /// 当账户尚未启用 TOTP 时，在同一事务内写入加密后的密钥、`last_step = step`、恢复码摘要并刷新安全戳，提交后撤销存量凭据；已启用时不写入并返回 `false`。
    fn enable_totp(
        &self,
        subject: &str,
        secret: &TotpSecret,
        step: i64,
        recovery_hashes: Vec<String>,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;

    /// 在同一事务内清除密钥、步长、全部恢复码并刷新安全戳，提交后撤销存量凭据；未启用时无操作。
    fn disable_totp(&self, subject: &str) -> impl Future<Output = Result<(), AuthError>> + Send;

    /// 账户已启用 TOTP 时整组替换恢复码摘要并返回 `true`；未启用时返回 `false`。
    fn replace_recovery_codes(
        &self,
        subject: &str,
        recovery_hashes: Vec<String>,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
}

/// [`TotpSetup::begin`] 生成的待确认绑定载荷，供客户端渲染二维码或手动录入密钥。
#[derive(Serialize)]
pub struct TotpEnrollment {
    /// `app.key` 签名的短期设置令牌，确认时原样回传给 [`TotpSetup::confirm`]。
    pub setup: String,
    /// 大写无填充 Base32 密钥文本，供手动录入验证器。
    pub secret: String,
    /// `otpauth://totp/...` URI，供客户端生成二维码。
    pub uri: String,
}

#[derive(Serialize, Deserialize)]
struct Setup {
    subject: String,
    secret: String,
}

/// 绑定指定账户存储与 guard 的 TOTP 自助管理入口，按 guard 隔离设置令牌用途与失败配额。
#[derive(Clone)]
pub struct TotpSetup<A> {
    signer: Signer,
    guard: String,
    purpose: String,
    limiter: RateLimiter,
    accounts: A,
}

impl<A: TotpAccounts> TotpSetup<A> {
    /// 构造绑定到 `guard` 与 `accounts` 的 TOTP 管理入口；`guard` 名称不合法时返回 [`GuardNameError`]。
    pub fn new(
        signer: Signer,
        guard: impl AsRef<str>,
        limiter: RateLimiter,
        accounts: A,
    ) -> Result<Self, GuardNameError> {
        let guard = GuardName::new(guard.as_ref())?;
        Ok(Self::bound(signer, &guard, limiter, accounts))
    }

    pub(crate) fn bound(
        signer: Signer,
        guard: &GuardName,
        limiter: RateLimiter,
        accounts: A,
    ) -> Self {
        Self {
            signer,
            guard: guard.as_str().to_owned(),
            purpose: format!("auth totp setup {guard}"),
            limiter,
            accounts,
        }
    }

    /// 生成新密钥与签名设置令牌；账户已启用 TOTP 时返回 409 `totp_enabled_conflict`（更换密钥须先停用）。
    pub async fn begin(
        &self,
        identity: impl AsRef<Identity>,
        issuer: &str,
        account: &str,
    ) -> Result<TotpEnrollment, AppErr> {
        let subject = self.subject(identity.as_ref())?;
        if self.accounts.totp(subject).await?.is_some() {
            return Err(already_enabled());
        }
        let secret = TotpSecret::generate()?;
        let setup = Setup {
            subject: subject.to_owned(),
            secret: secret.base32(),
        };
        Ok(TotpEnrollment {
            setup: self
                .signer
                .sign_token(&self.purpose, &setup, TOTP_SETUP_LIFETIME)?,
            uri: secret.provisioning_uri(issuer, account),
            secret: setup.secret,
        })
    }

    /// 校验验证器生成的首个验证码并正式启用 TOTP，返回一次性展示的恢复码明文列表。
    /// 设置令牌无效、过期或归属不符返回 422 `totp_invalid_setup`；验证码不符返回 422 `totp_invalid_code` 并与两步登录共享 [`TWO_FACTOR_QUOTA`]（超限 429 `rate_limited`）；并发已启用返回 409 `totp_enabled_conflict`。
    pub async fn confirm(
        &self,
        identity: impl AsRef<Identity>,
        setup: &str,
        code: &str,
    ) -> Result<Vec<String>, AppErr> {
        let subject = self.subject(identity.as_ref())?;
        let setup: Setup = self
            .signer
            .verify_token(&self.purpose, setup)
            .map_err(|_| setup_invalid())?;
        if setup.subject != subject {
            return Err(setup_invalid());
        }
        let secret = TotpSecret::from_base32(&setup.secret)?;
        let limit_key = format!("{}:{subject}", self.guard);
        admit_two_factor(&self.limiter, &limit_key).await?;
        let Some(step) = secret.verify(code, unix_secs()?, None) else {
            return Err(code_invalid());
        };
        let (codes, hashes) = fresh_recovery_codes()?;
        if !self
            .accounts
            .enable_totp(subject, &secret, step, hashes)
            .await?
        {
            return Err(already_enabled());
        }
        if let Err(error) = self.limiter.clear(&TWO_FACTOR_QUOTA, &limit_key).await {
            tracing::warn!(%error, "totp setup failure count was not cleared");
        }
        Ok(codes)
    }

    /// 停用当前身份的两步验证；本方法不校验密码，调用路由应挂在 [`require_recent_auth`](crate::auth::require_recent_auth) 之后。
    pub async fn disable(&self, identity: impl AsRef<Identity>) -> Result<(), AppErr> {
        Ok(self
            .accounts
            .disable_totp(self.subject(identity.as_ref())?)
            .await?)
    }

    /// 作废存量恢复码并生成新的一组恢复码明文；未启用 TOTP 时返回 409 `totp_disabled_conflict`，调用路由应挂在 [`require_recent_auth`](crate::auth::require_recent_auth) 之后。
    pub async fn regenerate_recovery_codes(
        &self,
        identity: impl AsRef<Identity>,
    ) -> Result<Vec<String>, AppErr> {
        let subject = self.subject(identity.as_ref())?;
        let (codes, hashes) = fresh_recovery_codes()?;
        if !self
            .accounts
            .replace_recovery_codes(subject, hashes)
            .await?
        {
            return Err(AppErr::new(
                StatusCode::CONFLICT,
                "two-factor authentication is not enabled",
            )
            .with_code("totp_disabled_conflict"));
        }
        Ok(codes)
    }

    fn subject<'a>(&self, identity: &'a Identity) -> Result<&'a str, AppErr> {
        if identity.guard().as_str() != self.guard {
            return Err(AppErr::unauthorized());
        }
        Ok(identity.subject())
    }
}

fn fresh_recovery_codes() -> Result<(Vec<String>, Vec<String>), AppErr> {
    let codes = recovery_codes(RECOVERY_CODE_COUNT)?;
    let hashes = codes
        .iter()
        .map(|code| generated_hash(code))
        .collect::<Result<Vec<_>, AppErr>>()?;
    Ok((codes, hashes))
}

pub(crate) fn generated_hash(code: &str) -> Result<String, AppErr> {
    hash_recovery_code(code)?
        .ok_or_else(|| AppErr::invariant("generated recovery code is malformed"))
}

fn already_enabled() -> AppErr {
    AppErr::new(
        StatusCode::CONFLICT,
        "two-factor authentication is already enabled",
    )
    .with_code("totp_enabled_conflict")
}

fn setup_invalid() -> AppErr {
    AppErr::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "totp setup is invalid or expired",
    )
    .with_code("totp_invalid_setup")
}

fn code_invalid() -> AppErr {
    AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid totp code")
        .with_code("totp_invalid_code")
}
