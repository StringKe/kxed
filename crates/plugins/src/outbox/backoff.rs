//! 统一 Outbox 指数退避策略。

use kxed_utils::retry::{BackoffPolicy, JitterMode};
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static JITTER_SEED: LazyLock<RandomState> = LazyLock::new(RandomState::new);
static JITTER_SEQ: AtomicU64 = AtomicU64::new(1);

/// 指数退避计划：`base * 2^(attempt - 1)`，封顶 `max`，支持可选抖动策略以分散重试尖峰。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackoffSchedule {
    base: Duration,
    max: Duration,
    jitter: JitterMode,
}

impl BackoffSchedule {
    /// 构造确定性指数退避计划（无抖动）；若 `base > max` 则以 `max` 截断起点。
    pub fn new(base: Duration, max: Duration) -> Self {
        Self {
            base: base.min(max),
            max,
            jitter: JitterMode::None,
        }
    }

    /// 配置退避抖动模式（默认 [`JitterMode::None`]）。
    #[must_use]
    pub fn with_jitter(mut self, jitter: JitterMode) -> Self {
        self.jitter = jitter;
        self
    }

    pub fn jitter(&self) -> JitterMode {
        self.jitter
    }

    /// 计算第 `attempt` 次失败后的退避时长（`attempt >= 1`）。
    pub fn delay_for_attempt(&self, attempt: u32) -> Duration {
        let sample = match self.jitter {
            JitterMode::None => 1.0,
            JitterMode::Full | JitterMode::Equal => sample_unit_random(),
        };
        self.delay_for_attempt_with_random(attempt, sample)
    }

    /// 纯函数计算带抖动的退避时长：`unit_random` 钳制在 `[0.0, 1.0]`，便于确定性测试。
    pub fn delay_for_attempt_with_random(&self, attempt: u32, unit_random: f64) -> Duration {
        BackoffPolicy::new(self.base, self.max)
            .with_jitter(self.jitter)
            .delay_for_attempt(attempt.saturating_sub(1), unit_random)
    }

    /// 计算第 `attempt` 次失败后的退避毫秒数（至少 1ms）。
    pub fn delay_ms_for_attempt(&self, attempt: u32) -> i64 {
        let sample = match self.jitter {
            JitterMode::None => 1.0,
            JitterMode::Full | JitterMode::Equal => sample_unit_random(),
        };
        self.delay_ms_for_attempt_with_random(attempt, sample)
    }

    /// 纯函数计算带抖动的退避毫秒数（至少 1ms）。
    pub fn delay_ms_for_attempt_with_random(&self, attempt: u32, unit_random: f64) -> i64 {
        let base_ms = kxed_utils::time::duration_ms_i64(self.base).max(1);
        let max_ms = kxed_utils::time::duration_ms_i64(self.max).max(base_ms);
        let delay = BackoffPolicy::new(
            Duration::from_millis(base_ms as u64),
            Duration::from_millis(max_ms as u64),
        )
        .with_jitter(self.jitter)
        .delay_for_attempt(attempt.saturating_sub(1), unit_random);
        kxed_utils::time::duration_ms_i64(delay).max(1)
    }
}

fn sample_unit_random() -> f64 {
    let seq = JITTER_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let bits = JITTER_SEED.hash_one((seq, nanos));
    ((bits >> 11) as f64) / ((1u64 << 53) as f64)
}

#[cfg(test)]
mod tests {
    use super::BackoffSchedule;
    use kxed_utils::retry::JitterMode;
    use std::time::Duration;

    #[test]
    fn exponential_backoff_caps_at_max() {
        let schedule = BackoffSchedule::new(Duration::from_millis(100), Duration::from_millis(350));
        assert_eq!(schedule.jitter(), JitterMode::None);
        assert_eq!(schedule.delay_for_attempt(1), Duration::from_millis(100));
        assert_eq!(schedule.delay_for_attempt(2), Duration::from_millis(200));
        assert_eq!(schedule.delay_for_attempt(3), Duration::from_millis(350));
        assert_eq!(schedule.delay_ms_for_attempt(1), 100);
        assert_eq!(schedule.delay_ms_for_attempt(3), 350);
    }

    #[test]
    fn jitter_modes_scale_within_bounds() {
        let equal = BackoffSchedule::new(Duration::from_millis(100), Duration::from_millis(400))
            .with_jitter(JitterMode::Equal);
        assert_eq!(equal.jitter(), JitterMode::Equal);
        assert_eq!(
            equal.delay_for_attempt_with_random(2, 0.0),
            Duration::from_millis(100)
        );
        assert_eq!(
            equal.delay_for_attempt_with_random(2, 0.5),
            Duration::from_millis(150)
        );
        assert_eq!(
            equal.delay_for_attempt_with_random(2, 1.0),
            Duration::from_millis(200)
        );

        let full = BackoffSchedule::new(Duration::from_millis(100), Duration::from_millis(400))
            .with_jitter(JitterMode::Full);
        assert_eq!(full.delay_for_attempt_with_random(2, 0.0), Duration::ZERO);
        assert_eq!(full.delay_ms_for_attempt_with_random(2, 0.0), 1);
        assert_eq!(full.delay_ms_for_attempt_with_random(2, 1.0), 200);
        for _ in 0..32 {
            let sampled = full.delay_for_attempt(2);
            assert!(sampled <= Duration::from_millis(200));
            let eq_sampled = equal.delay_for_attempt(2);
            assert!(
                eq_sampled >= Duration::from_millis(100)
                    && eq_sampled <= Duration::from_millis(200)
            );
        }
    }
}
