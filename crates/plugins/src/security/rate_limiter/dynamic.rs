use super::status::{RateStatus, admit_raw};
use super::{
    Backend, RateLimitError, RateLimiter, RateQuota, RateQuotaError, valid_name, valid_rate,
};
use std::net::IpAddr;
use std::time::Duration;

/// 按请求动态传入的限流配额值（不绑定固定命名空间，适用于 DB 配置的每调用方 RPM 等动态场景）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RateBudget {
    count: u32,
    period: Duration,
    burst: u32,
}

impl RateBudget {
    /// 构造每 `period` 补充 `count` 次、突发上限 `burst` 的动态配额；参数非法返回 [`RateQuotaError`]。
    pub fn try_per(count: u32, period: Duration, burst: u32) -> Result<Self, RateQuotaError> {
        if !valid_rate(count, period, burst) {
            return Err(RateQuotaError);
        }
        Ok(Self {
            count,
            period,
            burst,
        })
    }

    /// 编译期或固定参数构造动态配额；参数非法直接 panic。
    pub const fn per(count: u32, period: Duration, burst: u32) -> Self {
        if !valid_rate(count, period, burst) {
            panic!("invalid rate budget");
        }
        Self {
            count,
            period,
            burst,
        }
    }

    /// 便捷构造每分钟补充 `rpm` 次、突发上限 `burst` 的动态配额。
    pub fn try_per_minute(rpm: u32, burst: u32) -> Result<Self, RateQuotaError> {
        Self::try_per(rpm, Duration::from_secs(60), burst)
    }

    /// 返回每个周期内补充的次数。
    pub const fn count(self) -> u32 {
        self.count
    }

    /// 返回配额补充周期。
    pub const fn period(self) -> Duration {
        self.period
    }

    /// 返回允许累积的最大突发次数。
    pub const fn burst(self) -> u32 {
        self.burst
    }

    pub(crate) fn emission(self) -> Duration {
        crate::security::config::emission(self.period, self.count)
    }
}

impl RateLimiter {
    /// 将客户端 IP 归一化为限流桶键：IPv4 保持原址，IPv6 聚合至 `/64` 前缀，IPv4-mapped IPv6 归约为 IPv4。
    pub fn ip_key(ip: IpAddr) -> String {
        kxed_utils::net::source_prefix(ip).to_string()
    }

    /// 对客户端 IP（IPv6 自动按 `/64` 聚合）按 `quota` 扣减 1 次配额。
    pub async fn check_ip(&self, quota: &RateQuota, ip: IpAddr) -> Result<(), RateLimitError> {
        let key = Self::ip_key(ip);
        self.check(quota, &key).await
    }

    /// 只读查询客户端 IP（IPv6 自动按 `/64` 聚合）在 `quota` 下的剩余配额。
    pub async fn peek_ip(
        &self,
        quota: &RateQuota,
        ip: IpAddr,
    ) -> Result<RateStatus, RateLimitError> {
        let key = Self::ip_key(ip);
        self.peek(quota, &key).await
    }

    /// 对客户端 IP（IPv6 自动按 `/64` 聚合）原子扣减 `cost` 次配额。
    pub async fn hit_ip(
        &self,
        quota: &RateQuota,
        ip: IpAddr,
        cost: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let key = Self::ip_key(ip);
        self.hit(quota, &key, cost).await
    }

    /// 对客户端 IP（IPv6 自动按 `/64` 聚合）原子退回 `count` 次配额。
    pub async fn refund_ip(
        &self,
        quota: &RateQuota,
        ip: IpAddr,
        count: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let key = Self::ip_key(ip);
        self.refund(quota, &key, count).await
    }

    /// 清除客户端 IP（IPv6 自动按 `/64` 聚合）在 `quota` 下的计数记录。
    pub async fn clear_ip(&self, quota: &RateQuota, ip: IpAddr) -> Result<(), RateLimitError> {
        let key = Self::ip_key(ip);
        self.clear(quota, &key).await
    }

    /// 在动态命名空间 `scope` 下，按本次请求传入的 `budget` 对主体 `key` 扣减 1 次配额。
    /// 同一 `scope` 下不同调用方可携带任意数量的动态配额值而不受静态配额表数量上限限制。
    pub async fn check_dynamic(
        &self,
        scope: &str,
        key: &str,
        budget: RateBudget,
    ) -> Result<(), RateLimitError> {
        self.hit_dynamic(scope, key, budget, 1).await.map(drop)
    }

    /// 在动态命名空间 `scope` 下，对客户端 IP（IPv6 自动按 `/64` 聚合）按动态 `budget` 扣减 1 次配额。
    pub async fn check_dynamic_ip(
        &self,
        scope: &str,
        ip: IpAddr,
        budget: RateBudget,
    ) -> Result<(), RateLimitError> {
        let key = Self::ip_key(ip);
        self.check_dynamic(scope, &key, budget).await
    }

    /// 在动态命名空间 `scope` 下只读查询主体 `key` 在当前 `budget` 下的剩余配额。
    pub async fn peek_dynamic(
        &self,
        scope: &str,
        key: &str,
        budget: RateBudget,
    ) -> Result<RateStatus, RateLimitError> {
        if !valid_name(scope.as_bytes()) {
            return Err(RateLimitError::Unavailable);
        }
        match self.backend.as_ref() {
            Backend::Process(limiters) => limiters.peek_dynamic(scope, key, budget),
            #[cfg(feature = "security-redis")]
            Backend::Shared(counter) => counter.hit_dynamic(scope, key, budget, 0).await,
        }
    }

    /// 在动态命名空间 `scope` 下按 `budget` 原子扣减 `cost` 次配额；余量不足时整笔拒绝且不扣减。
    pub async fn hit_dynamic(
        &self,
        scope: &str,
        key: &str,
        budget: RateBudget,
        cost: u32,
    ) -> Result<RateStatus, RateLimitError> {
        if !valid_name(scope.as_bytes()) {
            return Err(RateLimitError::Unavailable);
        }
        if cost == 0 {
            return self.peek_dynamic(scope, key, budget).await;
        }
        if let Err(retry_after) = admit_raw(budget.emission(), budget.burst(), 0, cost) {
            return Err(RateLimitError::Limited { retry_after });
        }
        match self.backend.as_ref() {
            Backend::Process(limiters) => limiters.hit_dynamic(scope, key, budget, cost),
            #[cfg(feature = "security-redis")]
            Backend::Shared(counter) => counter.hit_dynamic(scope, key, budget, cost).await,
        }
    }

    /// 在动态命名空间 `scope` 下按 `budget` 原子退回 `count` 次配额。
    pub async fn refund_dynamic(
        &self,
        scope: &str,
        key: &str,
        budget: RateBudget,
        count: u32,
    ) -> Result<RateStatus, RateLimitError> {
        if !valid_name(scope.as_bytes()) {
            return Err(RateLimitError::Unavailable);
        }
        if count == 0 {
            return self.peek_dynamic(scope, key, budget).await;
        }
        match self.backend.as_ref() {
            Backend::Process(limiters) => limiters.refund_dynamic(scope, key, budget, count),
            #[cfg(feature = "security-redis")]
            Backend::Shared(counter) => counter.refund_dynamic(scope, key, budget, count).await,
        }
    }

    /// 清除动态命名空间 `scope` 下主体 `key` 的计数记录。
    pub async fn clear_dynamic(&self, scope: &str, key: &str) -> Result<(), RateLimitError> {
        if !valid_name(scope.as_bytes()) {
            return Err(RateLimitError::Unavailable);
        }
        match self.backend.as_ref() {
            Backend::Process(limiters) => {
                limiters.clear_dynamic(scope, key);
                Ok(())
            }
            #[cfg(feature = "security-redis")]
            Backend::Shared(counter) => counter.clear_dynamic(scope, key).await,
        }
    }
}
