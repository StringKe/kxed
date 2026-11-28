//! 账户表登录失败配额：硬性配额按 `(用户名, 来源)` 计数，来源另设跨用户名配额；账户维度满额后仅拦截本窗口内已在该账户用过放行机会的来源，防止分散来源连错锁死真实用户。
//! 限流键以 `|` 分隔（`guard` 名与 IP 均不含 `|`，用户名置于末尾，任意用户名均不会碰撞其他键）。

use super::SeaOrmAccounts;
use crate::security::{RateLimitError, RateQuota};
use kxed_core::AppErr;
use std::net::IpAddr;
use std::time::Duration;

/// 同一来源对同一已存在用户名的登录配额：60 秒内 5 次，满额返回 429 `rate_limited`，登录成功清零；不存在的用户名归入该来源共用的 5 次配额，避免随机用户名撑大计数表。
pub const LOGIN_QUOTA: RateQuota = RateQuota::per("auth-login", 5, Duration::from_secs(60), 5);

/// 全部来源对同一账户的登录配额：300 秒内 50 次；满额时每个来源每 300 秒仍放行一次，同时记录 `warn` 并计入 `kxed_auth_login_limit_saturation_total{limit="account"}`，登录成功清零。
pub const ACCOUNT_LOGIN_QUOTA: RateQuota =
    RateQuota::per("auth-login-account", 50, Duration::from_secs(300), 50);

/// 同一来源跨全部用户名的登录配额：60 秒内 20 次；查库前原子扣减，登录成功原子退回本轮扣减，用满后在查库前直接返回 429，被拒来源不占用数据库连接池。
pub const SOURCE_QUOTA: RateQuota =
    RateQuota::per("auth-login-source", 20, Duration::from_secs(60), 20);

const UNKNOWN_USER_QUOTA: RateQuota =
    RateQuota::per("auth-login-unknown", 5, Duration::from_secs(60), 5);
const SATURATED_PASS_QUOTA: RateQuota =
    RateQuota::per("auth-login-saturated", 1, Duration::from_secs(300), 1);

/// `None` 是没有 HTTP 请求的上下文（Task、命令），这些调用共用一个来源。
fn source_label(source: Option<IpAddr>) -> String {
    source.map_or_else(|| "unknown".to_owned(), |ip| ip.to_string())
}

impl SeaOrmAccounts {
    fn source_key(&self) -> String {
        format!("{}|{}", self.guard, source_label(self.source))
    }

    /// 查库之前原子地占一次来源额度：先看后计的两步之间，同一来源的并发请求会一起越过上限。
    pub(super) async fn admit_source(&self) -> Result<String, AppErr> {
        let key = self.source_key();
        self.limiter.check(&SOURCE_QUOTA, &key).await?;
        Ok(key)
    }

    /// 查到账户行之前只知道用户名是否存在：存在时按（用户名, 来源）计，返回清零时要用的键。
    pub(super) async fn admit_name(&self, username: &str) -> Result<String, AppErr> {
        let key = format!("{}|{username}", self.source_key());
        self.limiter.check(&LOGIN_QUOTA, &key).await?;
        Ok(key)
    }

    pub(super) async fn admit_unknown(&self) -> Result<(), AppErr> {
        Ok(self
            .limiter
            .check(&UNKNOWN_USER_QUOTA, &self.source_key())
            .await?)
    }

    /// 账户维度满额时只放行这个来源本窗口内的第一次尝试。
    pub(super) async fn admit_account(&self, id: i64) -> Result<String, AppErr> {
        let key = format!("{}|{id}", self.guard);
        match self.limiter.check(&ACCOUNT_LOGIN_QUOTA, &key).await {
            Err(RateLimitError::Limited { .. }) => {
                saturated(&key);
                let pass = format!("{}|{id}", self.source_key());
                self.limiter.check(&SATURATED_PASS_QUOTA, &pass).await?;
                Ok(key)
            }
            other => other.map(|()| key).map_err(AppErr::from),
        }
    }

    /// 密码校验通过后原子退回本次占用的来源配额并清理失败计数；退回或清理失败时配额按窗口自然恢复，不影响本次登录。
    pub(super) async fn forgive(&self, source: &str, keys: [(&RateQuota, &str); 2]) {
        if let Err(error) = self.limiter.refund(&SOURCE_QUOTA, source, 1).await {
            tracing::debug!(%error, "login source attempt was not refunded");
        }
        for (quota, key) in keys {
            if let Err(error) = self.limiter.clear(quota, key).await {
                tracing::warn!(%error, "login failure count was not cleared");
            }
        }
    }
}

/// 分散来源撞满账户额度时每个请求都走到这里。
fn saturated(bucket: &str) {
    if let Some(suppressed) = crate::auth::metrics::saturation::account_hit() {
        tracing::warn!(
            bucket,
            limit = ACCOUNT_LOGIN_QUOTA.burst(),
            suppressed,
            "account-wide login failures reached the limit; each source is admitted once per window"
        );
    }
}
