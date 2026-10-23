//! 不用 Fly 的 JSON 应用自助管理 TOTP：开始启用、用第一个码确认、停用与重新生成恢复码，对应 Fortify 的两步验证端点。
//! 待确认的密钥放进 `app.key` 签名的 setup token 交给客户端，确认之前不写账户行。

use crate::totp::{hash_recovery_code, recovery_codes, TotpSecret};
use crate::two_factor::admit_two_factor;
use crate::{AuthError, TwoFactorAccounts, UnavailableCause, TWO_FACTOR_QUOTA};
use kxed_core::crypto::Signer;
use kxed_core::{AppErr, GuardName, GuardNameError, Identity, StatusCode};
use kxed_plugin_security::RateLimiter;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::{Duration, UNIX_EPOCH};

/// 从开始启用到提交第一个码之间允许的时长，过期后重新开始。
pub const TOTP_SETUP_LIFETIME: Duration = Duration::from_secs(600);

/// 确认与重新生成时一次给出的恢复码条数，与 Fortify 相同。
pub const RECOVERY_CODE_COUNT: usize = 8;

/// 启用、停用与恢复码的持久化；读当前状态沿用 [`TwoFactorAccounts::totp`]，subject 都来自已认证的身份。
pub trait TotpAccounts: TwoFactorAccounts {
    /// 账户还没启用 TOTP 时在一个事务里写入密钥（应用加密后落库）、`last_step = step` 与恢复码摘要并返回 `true`；
    /// 已经启用时不写、返回 `false`，并发确认只有一个成功。
    fn enable_totp(
        &self,
        subject: &str,
        secret: &TotpSecret,
        step: i64,
        recovery_hashes: Vec<String>,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;

    /// 清除密钥、step 与全部恢复码；没启用时什么都不做。
    fn disable_totp(&self, subject: &str) -> impl Future<Output = Result<(), AuthError>> + Send;

    /// 已启用时整组替换恢复码摘要并返回 `true`，没启用时返回 `false`。
    fn replace_recovery_codes(
        &self,
        subject: &str,
        recovery_hashes: Vec<String>,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
}

/// [`TotpSetup::begin`] 的结果，整体作为 JSON 返回给客户端：`uri` 生成二维码，`secret` 供手动输入。
#[derive(Serialize)]
pub struct TotpEnrollment {
    pub setup: String,
    pub secret: String,
    pub uri: String,
}

#[derive(Serialize, Deserialize)]
struct Setup {
    subject: String,
    secret: String,
}

/// 绑定了账户表的 TOTP 管理入口，按 guard 区分 setup token 用途与失败计数：`with_accounts()` 的账户表用 `ctx.accounts()?.totp_setup()`，
/// 自己的账户表用 `ctx.totp_setup(accounts)?`，非缺省 guard 的账户表用 `ctx.totp_setup_of(guard, accounts)?`。
#[derive(Clone)]
pub struct TotpSetup<A> {
    signer: Signer,
    guard: String,
    purpose: String,
    limiter: RateLimiter,
    accounts: A,
}

impl<A: TotpAccounts> TotpSetup<A> {
    /// `guard` 与 `AuthGuard::new` 同一规则，不合规则时返回 `GuardNameError`。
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

    /// 生成新密钥；已启用的账户返回 409 `totp_enabled_conflict`，要换密钥先停用。`account` 是验证器 App 里显示的账户名。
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

    /// 用验证器 App 给出的第一个码确认，成功后写入账户并返回恢复码明文，只在这一次返回。
    /// setup token 被改、过期或属于别的账户 422 `totp_invalid_setup`；码不符 422 `totp_invalid_code`，
    /// 与登录第二步共用 [`TWO_FACTOR_QUOTA`] 的每账户计数，满额 429 `rate_limited`；已被并发确认启用时 409 `totp_enabled_conflict`。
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

    /// 本身不验密码也不做两步验证，路由要挂在 [`require_recent_auth`](crate::require_recent_auth) 之后。
    pub async fn disable(&self, identity: impl AsRef<Identity>) -> Result<(), AppErr> {
        Ok(self
            .accounts
            .disable_totp(self.subject(identity.as_ref())?)
            .await?)
    }

    /// 旧恢复码全部作废，返回新的一组明文；账户没启用 TOTP 时 409 `totp_disabled_conflict`。
    /// 与 `disable` 一样不验密码，路由要挂在 [`require_recent_auth`](crate::require_recent_auth) 之后。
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

    /// 别的 guard 的身份按未登录处理，不能改这个 guard 的账户。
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

/// `recovery_codes` 的码总是合法格式，摘要不出来是生成器与 `hash_recovery_code` 的格式不一致。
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

fn unix_secs() -> Result<i64, AuthError> {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_secs()).ok())
        .ok_or_else(|| AuthError::unavailable(UnavailableCause::Clock))
}
