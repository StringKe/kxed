//! 统一 Outbox 指数退避策略。

use kxed_utils::retry::BackoffPolicy;
use std::time::Duration;

/// 指数退避计划：`base * 2^(attempt - 1)`，封顶 `max`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackoffSchedule {
    base: Duration,
    max: Duration,
}

impl BackoffSchedule {
    /// 构造退避计划；若 `base > max` 则以 `max` 截断起点。
    pub fn new(base: Duration, max: Duration) -> Self {
        Self {
            base: base.min(max),
            max,
        }
    }

    /// 计算第 `attempt` 次失败后的退避时长（`attempt >= 1`）。
    pub fn delay_for_attempt(&self, attempt: u32) -> Duration {
        BackoffPolicy::new(self.base, self.max).raw_delay(attempt.saturating_sub(1))
    }

    /// 计算第 `attempt` 次失败后的退避毫秒数（至少 1ms）。
    pub fn delay_ms_for_attempt(&self, attempt: u32) -> i64 {
        let base_ms = kxed_utils::time::duration_ms_i64(self.base).max(1);
        let max_ms = kxed_utils::time::duration_ms_i64(self.max).max(base_ms);
        let delay = BackoffPolicy::new(
            Duration::from_millis(base_ms as u64),
            Duration::from_millis(max_ms as u64),
        )
        .raw_delay(attempt.saturating_sub(1));
        kxed_utils::time::duration_ms_i64(delay).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::BackoffSchedule;
    use std::time::Duration;

    #[test]
    fn exponential_backoff_caps_at_max() {
        let schedule = BackoffSchedule::new(Duration::from_millis(100), Duration::from_millis(350));
        assert_eq!(schedule.delay_for_attempt(1), Duration::from_millis(100));
        assert_eq!(schedule.delay_for_attempt(2), Duration::from_millis(200));
        assert_eq!(schedule.delay_for_attempt(3), Duration::from_millis(350));
        assert_eq!(schedule.delay_ms_for_attempt(1), 100);
        assert_eq!(schedule.delay_ms_for_attempt(3), 350);
    }
}
