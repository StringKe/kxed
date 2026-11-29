//! 重试退避纯函数计算、令牌桶纯状态机与错误可重试分类契约。

use std::time::Duration;

/// 退避抖动策略。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JitterMode {
    /// 不添加抖动，返回确定性指数退避时长。
    None,
    /// Full Jitter：在 `[0, cap_delay]` 内按随机因子均匀采样。
    Full,
    /// Equal Jitter：在 `[cap_delay / 2, cap_delay]` 内按随机因子均匀采样。
    Equal,
}

/// 指数退避参数配置。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackoffPolicy {
    initial: Duration,
    max: Duration,
    factor: f64,
    jitter: JitterMode,
}

impl BackoffPolicy {
    /// 创建指数退避策略，默认倍率为 `2.0` 且不启用抖动。
    pub fn new(initial: Duration, max: Duration) -> Self {
        let clamped_max = max.max(initial);
        Self {
            initial,
            max: clamped_max,
            factor: 2.0,
            jitter: JitterMode::None,
        }
    }

    /// 设置指数增长倍率（小于 `1.0` 或非有限值时钳制为 `1.0`）。
    pub fn with_factor(mut self, factor: f64) -> Self {
        self.factor = if factor.is_finite() && factor >= 1.0 {
            factor
        } else {
            1.0
        };
        self
    }

    /// 设置退避抖动模式。
    pub fn with_jitter(mut self, jitter: JitterMode) -> Self {
        self.jitter = jitter;
        self
    }

    /// 计算第 `attempt` 次重试（从 0 起）未加抖动时的上限退避时长。
    pub fn raw_delay(&self, attempt: u32) -> Duration {
        if self.initial.is_zero() || self.max.is_zero() {
            return Duration::ZERO;
        }
        let base_secs = self.initial.as_secs_f64();
        let max_secs = self.max.as_secs_f64();
        let exponent = i32::try_from(attempt).unwrap_or(i32::MAX);
        let scaled = base_secs * self.factor.powi(exponent);
        if !scaled.is_finite() || scaled >= max_secs {
            return self.max;
        }
        Duration::from_secs_f64(scaled.max(0.0))
    }

    /// 纯函数计算带抖动的退避时长：`unit_random` 钳制在 `[0.0, 1.0]`，便于确定性测试。
    pub fn delay_for_attempt(&self, attempt: u32, unit_random: f64) -> Duration {
        let cap = self.raw_delay(attempt);
        let sample = if unit_random.is_finite() {
            unit_random.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self.jitter {
            JitterMode::None => cap,
            JitterMode::Full => Duration::from_secs_f64(cap.as_secs_f64() * sample),
            JitterMode::Equal => {
                let half = cap.as_secs_f64() * 0.5;
                Duration::from_secs_f64(half + half * sample)
            }
        }
    }
}

/// 令牌桶限频的裁决结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenBucketOutcome {
    /// 令牌充足，请求放行。
    Allowed,
    /// 令牌不足，返回至少需要等待的建议时长。
    Rejected { retry_after: Duration },
}

/// 不依赖系统时钟的令牌桶限频纯状态机（调用方传入单调毫秒时间戳 `now_ms`）。
#[derive(Clone, Debug)]
pub struct TokenBucket {
    capacity: f64,
    refill_per_ms: f64,
    tokens: f64,
    last_refill_ms: u64,
}

impl TokenBucket {
    /// 创建初始满桶的令牌桶状态机。
    pub fn new(capacity: f64, refill_per_sec: f64, now_ms: u64) -> Self {
        let cap = if capacity.is_finite() && capacity > 0.0 {
            capacity
        } else {
            0.0
        };
        let rate = if refill_per_sec.is_finite() && refill_per_sec > 0.0 {
            refill_per_sec / 1_000.0
        } else {
            0.0
        };
        Self {
            capacity: cap,
            refill_per_ms: rate,
            tokens: cap,
            last_refill_ms: now_ms,
        }
    }

    /// 尝试消耗 `cost` 个令牌，返回放行或需等待的时长。
    pub fn acquire(&mut self, now_ms: u64, cost: f64) -> TokenBucketOutcome {
        self.refill(now_ms);
        let needed = if cost.is_finite() && cost > 0.0 {
            cost
        } else {
            0.0
        };
        if needed <= self.tokens {
            self.tokens -= needed;
            return TokenBucketOutcome::Allowed;
        }
        let deficit = needed - self.tokens;
        let retry_after = if self.refill_per_ms > 0.0 {
            let wait_ms = (deficit / self.refill_per_ms).ceil().max(1.0);
            Duration::from_millis(wait_ms as u64)
        } else {
            Duration::MAX
        };
        TokenBucketOutcome::Rejected { retry_after }
    }

    /// 判断并尝试消耗 1 个令牌。
    pub fn allows(&mut self, now_ms: u64) -> bool {
        matches!(self.acquire(now_ms, 1.0), TokenBucketOutcome::Allowed)
    }

    /// 判断并尝试消耗指定数量令牌。
    pub fn allows_cost(&mut self, now_ms: u64, cost: f64) -> bool {
        matches!(self.acquire(now_ms, cost), TokenBucketOutcome::Allowed)
    }

    /// 推进时钟并返回当前可用令牌数。
    pub fn available_tokens(&mut self, now_ms: u64) -> f64 {
        self.refill(now_ms);
        self.tokens
    }

    fn refill(&mut self, now_ms: u64) {
        if now_ms <= self.last_refill_ms {
            return;
        }
        let elapsed_ms = (now_ms - self.last_refill_ms) as f64;
        self.tokens = (self.tokens + elapsed_ms * self.refill_per_ms).min(self.capacity);
        self.last_refill_ms = now_ms;
    }
}

/// 错误可重试分类契约，供外呼、任务与聚合等组件统一查询重试策略。
pub trait Retryable {
    /// 当前错误是否允许重试。
    fn is_retryable(&self) -> bool;

    /// 若错误携带服务端建议等待时长（如 `Retry-After`），优先使用该时长。
    fn retry_after(&self) -> Option<Duration> {
        None
    }
}
