//! JSON 两步登录：密码通过后给出短期 challenge，第二步提交 TOTP 码或恢复码，验过才由应用签发正式 token。
//! challenge 是 `app.key` 签名的 token，不进认证存储，bearer 认证不认它，拿着它访问不了任何要求身份的路由。

use crate::totp::{is_totp_code, TotpSecret};
use crate::{AuthError, AuthPrincipal, UnavailableCause};
use kxed_core::crypto::Signer;
use kxed_core::{AppErr, GuardName, StatusCode};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::{Duration, UNIX_EPOCH};

/// 密码通过到提交第二因素之间允许的时长，过期后要重新输入密码。
pub const LOGIN_CHALLENGE_TTL: Duration = Duration::from_secs(300);

/// 账户已存的 TOTP 密钥（应用落库前加密，读出时解密）与最近一次成功的 step。
pub struct StoredTotp {
    pub secret: TotpSecret,
    pub last_step: Option<i64>,
}

/// 第二因素的持久化由应用实现；三个方法都只按 challenge 里已签名的 subject 查询与写入。
pub trait SecondFactorAccounts: Send + Sync {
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

    /// 用 `verify_recovery_code` 找到匹配的摘要并在同一事务里删除它，删到才返回 `true`。
    fn consume_recovery_code(
        &self,
        subject: &str,
        code: &str,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
}

#[derive(Serialize, Deserialize)]
struct Challenge {
    subject: String,
    tenant: Option<String>,
}

/// `ctx.two_factor_login()?` 返回的入口，按缺省 guard 区分 challenge 用途。
#[derive(Clone)]
pub struct TwoFactorLogin {
    signer: Signer,
    purpose: String,
}

impl TwoFactorLogin {
    pub fn new(signer: Signer, guard: &GuardName) -> Self {
        Self {
            signer,
            purpose: format!("auth two-factor {}", guard.as_str()),
        }
    }

    /// 密码已验过、账户启用了第二因素时调用；challenge 只带 subject 与 tenant，签发正式 token 前由应用补安全戳。
    pub fn challenge(&self, principal: &AuthPrincipal) -> Result<String, AppErr> {
        let challenge = Challenge {
            subject: principal.subject.clone(),
            tenant: principal.tenant.clone(),
        };
        Ok(self
            .signer
            .sign_token(&self.purpose, &challenge, LOGIN_CHALLENGE_TTL)?)
    }

    /// 被改过、过期或属于其他 guard 的 challenge 返回 401 `login_challenge_invalid`，客户端回到密码那一步。
    pub fn open(&self, challenge: &str) -> Result<PendingLogin, AppErr> {
        let challenge: Challenge =
            self.signer
                .verify_token(&self.purpose, challenge)
                .map_err(|_| {
                    AppErr::new(
                        StatusCode::UNAUTHORIZED,
                        "login challenge is invalid or expired",
                    )
                    .with_code("login_challenge_invalid")
                })?;
        Ok(PendingLogin {
            subject: challenge.subject,
            tenant: challenge.tenant,
        })
    }
}

/// 已过密码、待验第二因素的登录。
#[derive(Debug)]
pub struct PendingLogin {
    subject: String,
    tenant: Option<String>,
}

impl PendingLogin {
    /// 账户维度的失败计数用它作 key：它来自签名的 challenge，不是请求体里自报的用户名。
    pub fn subject(&self) -> &str {
        &self.subject
    }

    pub fn tenant(&self) -> Option<&str> {
        self.tenant.as_deref()
    }

    /// 6 位数字按 TOTP 校验并推进 step，其他输入按恢复码消费；不符、重放或账户没启用 TOTP 都是 401 `second_factor_invalid`。
    pub async fn verify(
        &self,
        accounts: &impl SecondFactorAccounts,
        code: &str,
    ) -> Result<(), AppErr> {
        let code = code.trim();
        let accepted = if is_totp_code(code) {
            match accounts.totp(&self.subject).await? {
                Some(stored) => match stored
                    .secret
                    .verify(code, unix_seconds()?, stored.last_step)
                {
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
                AppErr::new(StatusCode::UNAUTHORIZED, "invalid second factor")
                    .with_code("second_factor_invalid"),
            );
        }
        Ok(())
    }

    pub fn into_principal(self) -> AuthPrincipal {
        AuthPrincipal {
            subject: self.subject,
            tenant: self.tenant,
            security_stamp: None,
        }
    }
}

fn unix_seconds() -> Result<i64, AuthError> {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_secs()).ok())
        .ok_or_else(|| AuthError::unavailable(UnavailableCause::Clock))
}
