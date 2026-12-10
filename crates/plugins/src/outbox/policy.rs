//! 统一 Outbox Relay 运行策略（轮询、批量、重试上限、租约与指数退避）。

use super::BackoffSchedule;
use std::time::Duration;

/// Outbox Relay 的核心运行策略参数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutboxRelayPolicy {
    /// 空闲时的轮询间隔。
    pub poll_interval: Duration,
    /// 单轮最多领取的待处理行数。
    pub batch_size: u32,
    /// 单行最大尝试次数，超过后进入死信。
    pub max_attempts: u32,
    /// 单轮领取的租约时长。
    pub lease_duration: Duration,
    /// 失败后的指数退避计划。
    pub backoff: BackoffSchedule,
}

impl OutboxRelayPolicy {
    /// 构造统一的 Outbox Relay 运行策略。
    pub const fn new(
        poll_interval: Duration,
        batch_size: u32,
        max_attempts: u32,
        lease_duration: Duration,
        backoff: BackoffSchedule,
    ) -> Self {
        Self {
            poll_interval,
            batch_size,
            max_attempts,
            lease_duration,
            backoff,
        }
    }

    /// 第 `attempts` 次失败后的指数退避时长（`attempts >= 1`）。
    pub fn backoff(&self, attempts: u32) -> Duration {
        self.backoff.delay_for_attempt(attempts)
    }

    /// 第 `attempts` 次失败后的指数退避毫秒数（至少 1ms）。
    pub fn backoff_ms(&self, attempts: u32) -> i64 {
        self.backoff.delay_ms_for_attempt(attempts)
    }

    /// 一轮领取可用于投递或写入的时长：四分之三租约，余下四分之一留作与接手者之间的间隔。
    pub fn round_budget(&self) -> Duration {
        self.lease_duration - self.lease_duration / 4
    }

    /// 停机未显式发布 `release` 期限时的默认还租宽限：四分之一租约。
    pub fn release_fallback(&self) -> Duration {
        self.lease_duration / 4
    }

    /// 租约毫秒数（至少 1ms）。
    pub fn lease_duration_ms(&self) -> i64 {
        kxed_utils::time::duration_ms_i64(self.lease_duration).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::OutboxRelayPolicy;
    use crate::outbox::BackoffSchedule;
    use std::time::Duration;

    #[test]
    fn round_budget_and_release_fallback_partition_lease_duration() {
        let policy = OutboxRelayPolicy::new(
            Duration::from_millis(500),
            100,
            10,
            Duration::from_secs(30),
            BackoffSchedule::new(Duration::from_millis(500), Duration::from_secs(60)),
        );
        assert_eq!(
            policy.round_budget() + policy.release_fallback(),
            policy.lease_duration
        );
        assert_eq!(policy.release_fallback(), Duration::from_millis(7_500));
        assert_eq!(policy.lease_duration_ms(), 30_000);
        assert_eq!(policy.backoff(1), Duration::from_millis(500));
        assert_eq!(policy.backoff(3), Duration::from_secs(2));
        assert_eq!(policy.backoff_ms(40), 60_000);
    }
}
