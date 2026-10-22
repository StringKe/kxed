//! JSON 两步登录：密码通过后给出短期 challenge，第二步提交 TOTP 码或恢复码，验过才由应用签发正式 token。
//! challenge 是 `app.key` 签名的 token，不进认证存储，bearer 认证不认它，拿着它访问不了任何要求身份的路由。

use crate::observer::AuthEvents;
use crate::totp::{is_totp_code, TotpSecret};
use crate::{AuthError, AuthPrincipal, UnavailableCause};
use kxed_core::crypto::Signer;
use kxed_core::{AppErr, GuardName, GuardNameError, StatusCode};
use kxed_plugin_security::{RateLimitError, RateLimiter, RateQuota};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::{Duration, UNIX_EPOCH};
use subtle::ConstantTimeEq;

/// 密码通过到提交两步验证码之间允许的时长，过期后要重新输入密码。
pub const LOGIN_CHALLENGE_LIFETIME: Duration = Duration::from_secs(300);

/// 第二步按账户计数的额度：300 秒内 5 次，与 Fly 的两步验证相同；验过即清零，满额返回 429 `rate_limited`，
/// 同时写 `two-factor failures reached the limit` warn 并计入 `kxed_auth_login_limit_saturation_total{limit="two_factor"}`。
pub const TWO_FACTOR_QUOTA: RateQuota =
    RateQuota::per("auth-two-factor", 5, Duration::from_secs(300), 5);

/// JSON 两步登录的密码一步的结论，`with_accounts()` 账户表的 `SeaOrmAccounts::login` 与 Fly 的 `FlyTwoFactor::login` 共用。
/// principal 带账户当前的安全戳，改密码、停用都会撤销签出的 token。
#[derive(Debug)]
pub enum LoginStep {
    /// 没启用 TOTP 的账户，交给同一个句柄的 `auth_sessions()` 签发。
    Authenticated(AuthPrincipal),
    /// 启用了 TOTP 的账户：challenge 交给客户端，第二步连同验证码交给同一个句柄的 `verify(challenge, code)`。
    Challenge(String),
}

/// 账户已存的 TOTP 密钥（应用落库前加密，读出时解密）与最近一次成功的 step。
pub struct StoredTotp {
    pub secret: TotpSecret,
    pub last_step: Option<i64>,
}

/// 两步验证的持久化由应用实现；各方法都只按 challenge 里已签名的 subject 查询与写入。
pub trait TwoFactorAccounts: Send + Sync {
    /// 账户当前的安全戳；不用安全戳时返回 `None`。账户已删除或停用时返回 `None`，签过戳的 challenge 随之作废。
    fn security_stamp(
        &self,
        subject: &str,
    ) -> impl Future<Output = Result<Option<String>, AuthError>> + Send;

    /// 账户没有启用 TOTP 时返回 `None`。
    fn totp(
        &self,
        subject: &str,
    ) -> impl Future<Output = Result<Option<StoredTotp>, AuthError>> + Send;

    /// 只在已存 step 为空或早于 `step` 时写入并返回 `true`；并发提交同一个码时只有一个得到 `true`。
    fn advance_totp(
        &self,
        subject: &str,
        step: i64,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;

    /// 用 `matches_recovery_code` 找到匹配的摘要并在同一事务里删除它，删到才返回 `true`。
    fn consume_recovery_code(
        &self,
        subject: &str,
        code: &str,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
}

/// `ctx.require_state::<T>()?` 取出的 `Arc` 句柄直接传给 [`PendingLogin::verify`]，不必写 `&*`。
impl<T: TwoFactorAccounts> TwoFactorAccounts for std::sync::Arc<T> {
    fn security_stamp(
        &self,
        subject: &str,
    ) -> impl Future<Output = Result<Option<String>, AuthError>> + Send {
        (**self).security_stamp(subject)
    }

    fn totp(
        &self,
        subject: &str,
    ) -> impl Future<Output = Result<Option<StoredTotp>, AuthError>> + Send {
        (**self).totp(subject)
    }

    fn advance_totp(
        &self,
        subject: &str,
        step: i64,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send {
        (**self).advance_totp(subject, step)
    }

    fn consume_recovery_code(
        &self,
        subject: &str,
        code: &str,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send {
        (**self).consume_recovery_code(subject, code)
    }
}

#[derive(Serialize, Deserialize)]
struct Challenge {
    subject: String,
    tenant: Option<String>,
    security_stamp: Option<String>,
}

/// `ctx.two_factor_login()?`（缺省 guard）与 `ctx.two_factor_login_of(guard)?` 返回的入口，按 guard 区分 challenge 用途与失败计数。
#[derive(Clone)]
pub struct TwoFactorLogin {
    signer: Signer,
    guard: GuardName,
    purpose: String,
    limiter: RateLimiter,
    events: AuthEvents,
}

impl TwoFactorLogin {
    /// `limiter` 记第二步的失败次数；`ctx.two_factor_login()` 与 `two_factor_login_of` 取 `SecurityPlugin` 发布的那个，没装时用 `AuthPlugin` 发布的本 App 进程内计数。
    /// `guard` 与 `AuthGuard::new` 同一规则，不合规则时返回 `GuardNameError`，challenge 不会签在不存在的 guard 用途下。
    pub fn new(
        signer: Signer,
        guard: impl AsRef<str>,
        limiter: RateLimiter,
    ) -> Result<Self, GuardNameError> {
        Ok(Self::bound(
            signer,
            &GuardName::new(guard.as_ref())?,
            limiter,
        ))
    }

    pub(crate) fn bound(signer: Signer, guard: &GuardName, limiter: RateLimiter) -> Self {
        Self {
            signer,
            guard: guard.clone(),
            purpose: format!("auth two-factor {guard}"),
            limiter,
            events: AuthEvents::default(),
        }
    }

    /// 第二步的失败与限流交给这个 guard 的观察者。
    pub(crate) fn observed(mut self, events: &AuthEvents) -> Self {
        self.events = events.clone();
        self
    }

    /// 密码已验过、账户启用了两步验证时调用；challenge 带 principal 的安全戳，第二步与账户当前的戳比对。
    pub fn challenge(&self, principal: &AuthPrincipal) -> Result<String, AppErr> {
        let challenge = Challenge {
            subject: principal.subject.clone(),
            tenant: principal.tenant.clone(),
            security_stamp: principal.security_stamp.clone(),
        };
        Ok(self
            .signer
            .sign_token(&self.purpose, &challenge, LOGIN_CHALLENGE_LIFETIME)?)
    }

    /// 被改过、过期或属于其他 guard 的 challenge 返回 401 `invalid_login_challenge`，客户端回到密码那一步。
    pub fn open(&self, challenge: &str) -> Result<PendingLogin, AppErr> {
        let challenge: Challenge = self
            .signer
            .verify_token(&self.purpose, challenge)
            .map_err(|_| challenge_invalid())?;
        Ok(PendingLogin {
            limit_key: format!("{}:{}", self.guard, challenge.subject),
            subject: challenge.subject,
            tenant: challenge.tenant,
            security_stamp: challenge.security_stamp,
            limiter: self.limiter.clone(),
            guard: self.guard.clone(),
            events: self.events.clone(),
        })
    }
}

/// 已过密码、待做两步验证的登录。
#[derive(Debug)]
pub struct PendingLogin {
    subject: String,
    tenant: Option<String>,
    security_stamp: Option<String>,
    limit_key: String,
    limiter: RateLimiter,
    guard: GuardName,
    events: AuthEvents,
}

impl PendingLogin {
    /// 来自签名的 challenge，不是请求体里自报的用户名。
    pub fn subject(&self) -> &str {
        &self.subject
    }

    pub fn tenant(&self) -> Option<&str> {
        self.tenant.as_deref()
    }

    /// challenge 签发时账户的安全戳。账户 service 自己核对戳并计失败次数时（Fly 的 `FlyTwoFactor`）不经 [`Self::verify`]，按它比对。
    pub fn security_stamp(&self) -> Option<&str> {
        self.security_stamp.as_deref()
    }

    /// 验过才交出要签发的 principal，带 challenge 里签过的安全戳；先比对戳，改过密码、停用或删除的账户 401
    /// `invalid_login_challenge` 且不消费码。再按 [`TWO_FACTOR_QUOTA`] 计一次额度（满额 429 `rate_limited`），
    /// 6 位数字按 TOTP 校验并推进 step，其他按恢复码消费；不符、重放或没启用 TOTP 都是 401 `invalid_two_factor`；401 与 429 各发一个 `AuthEvent`。
    pub async fn verify(
        self,
        accounts: &impl TwoFactorAccounts,
        code: &str,
    ) -> Result<AuthPrincipal, AppErr> {
        let (events, guard, subject) = (
            self.events.clone(),
            self.guard.clone(),
            self.subject.clone(),
        );
        let verified = self.check(accounts, code).await;
        if let Err(error) = &verified {
            events.rejected(&guard, error, Some(&subject));
        }
        verified
    }

    async fn check(
        self,
        accounts: &impl TwoFactorAccounts,
        code: &str,
    ) -> Result<AuthPrincipal, AppErr> {
        let current = accounts.security_stamp(&self.subject).await?;
        if !same_stamp(current.as_deref(), self.security_stamp.as_deref()) {
            return Err(challenge_invalid());
        }
        admit_two_factor(&self.limiter, &self.limit_key).await?;
        let code = code.trim();
        let accepted = if is_totp_code(code) {
            match accounts.totp(&self.subject).await? {
                Some(stored) => match stored.secret.verify(code, unix_secs()?, stored.last_step) {
                    Some(step) => accounts.advance_totp(&self.subject, step).await?,
                    None => false,
                },
                None => false,
            }
        } else {
            accounts.consume_recovery_code(&self.subject, code).await?
        };
        if !accepted {
            return Err(
                AppErr::new(StatusCode::UNAUTHORIZED, "invalid two-factor code")
                    .with_code("invalid_two_factor"),
            );
        }
        // 码已消费：清零失败时额度照常按时间补回，这次登录仍然成立。
        if let Err(error) = self.limiter.clear(&TWO_FACTOR_QUOTA, &self.limit_key).await {
            tracing::warn!(%error, "two-factor failure count was not cleared");
        }
        Ok(AuthPrincipal {
            subject: self.subject,
            tenant: self.tenant,
            security_stamp: self.security_stamp,
            impersonation: None,
        })
    }
}

/// 按 [`TWO_FACTOR_QUOTA`] 计一次；满额时计入 `kxed_auth_login_limit_saturation_total{limit="two_factor"}` 并限频写 warn。
pub(crate) async fn admit_two_factor(limiter: &RateLimiter, key: &str) -> Result<(), AppErr> {
    let admitted = limiter.check(&TWO_FACTOR_QUOTA, key).await;
    if matches!(admitted, Err(RateLimitError::Limited { .. })) {
        if let Some(suppressed) = crate::saturation::TWO_FACTOR.hit() {
            tracing::warn!(
                user = key,
                limit = TWO_FACTOR_QUOTA.burst(),
                suppressed,
                "two-factor failures reached the limit"
            );
        }
    }
    Ok(admitted?)
}

fn same_stamp(current: Option<&str>, signed: Option<&str>) -> bool {
    match (current, signed) {
        (None, None) => true,
        (Some(current), Some(signed)) => bool::from(current.as_bytes().ct_eq(signed.as_bytes())),
        _ => false,
    }
}

fn challenge_invalid() -> AppErr {
    AppErr::new(
        StatusCode::UNAUTHORIZED,
        "login challenge is invalid or expired, or the account has changed; sign in again",
    )
    .with_code("invalid_login_challenge")
}

fn unix_secs() -> Result<i64, AuthError> {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_secs()).ok())
        .ok_or_else(|| AuthError::unavailable(UnavailableCause::Clock))
}
