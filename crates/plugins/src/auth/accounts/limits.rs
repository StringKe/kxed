//! 账户表登录失败配额：直接复用通用 [`AuthRateLimiter`] 实现来源、`(用户名, 来源)` 与账户全局三维防撞库限流。

use super::SeaOrmAccounts;
use crate::auth::{
    AuthRateLimiter, AUTH_IDENTIFIER_QUOTA, AUTH_IDENTIFIER_SOURCE_QUOTA, AUTH_SOURCE_QUOTA,
};
use crate::security::RateQuota;
use kxed_core::AppErr;

/// 同一来源对同一已存在用户名的登录配额：60 秒内 5 次，满额返回 429 `rate_limited`，登录成功清零；不存在的用户名归入该来源共用的 5 次配额，避免随机用户名撑大计数表。
pub const LOGIN_QUOTA: RateQuota = AUTH_IDENTIFIER_SOURCE_QUOTA;

/// 全部来源对同一账户的登录配额：300 秒内 50 次；满额时每个来源每 300 秒仍放行一次，同时记录 `warn` 并计入 `kxed_auth_login_limit_saturation_total{limit="account"}`，登录成功清零。
pub const ACCOUNT_LOGIN_QUOTA: RateQuota = AUTH_IDENTIFIER_QUOTA;

/// 同一来源跨全部用户名的登录配额：60 秒内 20 次；查库前原子扣减，登录成功原子退回本轮扣减，用满后在查库前直接返回 429，被拒来源不占用数据库连接池。
pub const SOURCE_QUOTA: RateQuota = AUTH_SOURCE_QUOTA;

impl SeaOrmAccounts {
    fn rate_limiter(&self) -> AuthRateLimiter {
        AuthRateLimiter::new(self.limiter.clone())
    }

    /// 查库之前原子地占一次来源额度：先看后计的两步之间，同一来源的并发请求会一起越过上限。
    pub(super) async fn admit_source(&self) -> Result<(), AppErr> {
        self.rate_limiter()
            .admit_source(&self.guard, self.source)
            .await
    }

    /// 查到账户行之后按 `(用户名, 来源)` 计数。
    pub(super) async fn admit_name(&self, username: &str) -> Result<(), AppErr> {
        self.rate_limiter()
            .admit_identifier_from_source(&self.guard, username, self.source)
            .await
    }

    pub(super) async fn admit_unknown(&self) -> Result<(), AppErr> {
        self.rate_limiter()
            .admit_unknown(&self.guard, self.source)
            .await
    }

    /// 账户维度满额时只放行这个来源本窗口内的第一次尝试。
    pub(super) async fn admit_account(&self, id: i64) -> Result<(), AppErr> {
        self.rate_limiter()
            .admit_account(&self.guard, &id.to_string(), self.source)
            .await
    }

    /// 密码校验通过后原子退回本次占用的来源配额并清理失败计数；退回或清理失败时配额按窗口自然恢复，不影响本次登录。
    pub(super) async fn forgive(&self, username: &str, id: i64) {
        self.rate_limiter()
            .clear_account(&self.guard, username, &id.to_string(), self.source)
            .await;
    }
}
