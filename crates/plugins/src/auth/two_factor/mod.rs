//! JSON 两步登录：密码校验通过后签发短期挑战令牌，第二步校验 TOTP 验证码或恢复码后再签发正式凭据。
//! 挑战令牌由 `app.key` 签名，不写入认证存储，也不能作为 Bearer 凭据访问受保护路由。

pub(crate) mod setup;
pub(crate) mod totp;

use crate::auth::observer::AuthEvents;
use crate::auth::{AuthError, AuthPrincipal, UnavailableCause};
use crate::security::{RateLimitError, RateLimiter, RateQuota};
use kxed_core::crypto::Signer;
use kxed_core::{AppErr, GuardName, GuardNameError, StatusCode};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::{Duration, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use totp::{is_totp_code, TotpSecret};

/// 密码校验通过到提交两步验证码之间允许的最长间隔，过期后须重新校验密码。
pub const LOGIN_CHALLENGE_LIFETIME: Duration = Duration::from_secs(300);

/// 两步验证按账户计数的失败配额：300 秒内最多 5 次，验证成功后清零，超限返回 429 `rate_limited` 并计入饱和指标。
pub const TWO_FACTOR_QUOTA: RateQuota =
    RateQuota::per("auth-two-factor", 5, Duration::from_secs(300), 5);

/// 两步登录第一步（密码校验）的结果。`AuthPrincipal` 携带账户当前安全戳，改密或停用后已签发凭据随之失效。
#[derive(Debug)]
pub enum LoginStep {
    /// 账户未启用两步验证，可直接交给 `AuthSessions` 签发凭据。
    Authenticated(AuthPrincipal),
    /// 账户已启用两步验证，返回挑战令牌供客户端在第二步连同验证码提交校验。
    Challenge(String),
}

/// 账户持久化的 TOTP 共享密钥与最近一次验证通过的时间步。
pub struct StoredTotp {
    /// 解密后的 TOTP 共享密钥。
    pub secret: TotpSecret,
    /// 最近一次验证通过的 30 秒时间步，用于拒绝重放。
    pub last_step: Option<i64>,
}

/// 两步验证的账户存储契约；各方法均按挑战令牌中已签名的 `subject` 读写。
pub trait TwoFactorAccounts: Send + Sync {
    /// 读取账户当前安全戳；未使用安全戳时返回 `None`，账户已删除或停用时返回 `None` 使带戳挑战作废。
    fn security_stamp(
        &self,
        subject: &str,
    ) -> impl Future<Output = Result<Option<String>, AuthError>> + Send;

    /// 读取账户已启用的 TOTP 密钥与最近步长；未启用时返回 `None`。
    fn totp(
        &self,
        subject: &str,
    ) -> impl Future<Output = Result<Option<StoredTotp>, AuthError>> + Send;

    /// 仅在已存步长为空或早于 `step` 时推进步长并返回 `true`，保证同一时间步验证码并发提交只生效一次。
    fn advance_totp(
        &self,
        subject: &str,
        step: i64,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;

    /// 用 [`matches_recovery_code`](crate::auth::matches_recovery_code) 匹配摘要并在同一事务内删除，删除成功才返回 `true`。
    fn consume_recovery_code(
        &self,
        subject: &str,
        code: &str,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
}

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

/// 按 guard 隔离挑战令牌签名用途与失败计数的两步登录入口，由 `ctx.two_factor_login()?` 或 `ctx.two_factor_login_of(guard)?` 获取。
#[derive(Clone)]
pub struct TwoFactorLogin {
    signer: Signer,
    guard: GuardName,
    purpose: String,
    limiter: RateLimiter,
    events: AuthEvents,
}

impl TwoFactorLogin {
    /// 构造指定 `guard` 的两步登录入口；`guard` 名称不合法时返回 [`GuardNameError`]。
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

    pub(crate) fn observed(mut self, events: &AuthEvents) -> Self {
        self.events = events.clone();
        self
    }

    /// 为已通过密码校验且启用两步验证的主体签发短期挑战令牌，令牌内绑定主体当前安全戳。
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

    /// 验签并解开挑战令牌；篡改、过期或属于其他 guard 的令牌返回 401 `invalid_login_challenge`。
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

/// 已通过密码校验、等待完成两步验证的挂起登录状态。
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
    /// 挑战令牌中签名的账户标识。
    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// 挑战令牌绑定的租户标识。
    pub fn tenant(&self) -> Option<&str> {
        self.tenant.as_deref()
    }

    /// 挑战令牌签发时的账户安全戳，供自行校验安全戳与限流的账户服务比对。
    pub fn security_stamp(&self) -> Option<&str> {
        self.security_stamp.as_deref()
    }

    /// 核对安全戳并按 [`TWO_FACTOR_QUOTA`] 限流后校验 6 位 TOTP 码或恢复码；安全戳不符返回 401 `invalid_login_challenge`，验证码无效或重放返回 401 `invalid_two_factor`，401 与 429 均触发对应的 `AuthEvent`。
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
        // 验证码已消费，清零失败时配额按窗口自然恢复，不影响本次登录成立。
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

/// 扣减一次 [`TWO_FACTOR_QUOTA`] 配额；超限时计入 `kxed_auth_login_limit_saturation_total{limit="two_factor"}` 并限频输出告警。
pub(crate) async fn admit_two_factor(limiter: &RateLimiter, key: &str) -> Result<(), AppErr> {
    let admitted = limiter.check(&TWO_FACTOR_QUOTA, key).await;
    if matches!(admitted, Err(RateLimitError::Limited { .. })) {
        if let Some(suppressed) = crate::auth::metrics::saturation::two_factor_hit() {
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

pub(super) fn unix_secs() -> Result<i64, AuthError> {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_secs()).ok())
        .ok_or_else(|| AuthError::unavailable(UnavailableCause::Clock))
}
