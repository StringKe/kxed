//! 出站节流门控的约束定义、优先级与保守 AIMD 配置。

use std::time::Duration;

/// 出站调用优先级：后台流量在令牌桶配置了预留比例时不会抢光前台配额。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PacerPriority {
    #[default]
    Foreground,
    Background,
}

/// 单条出站节流约束维度。
#[derive(Clone, Debug, PartialEq)]
pub enum PacerConstraint {
    /// 最小发送间隔约束（例如单 Bot 35ms、单 Chat 1000ms）。
    MinInterval {
        dimension: String,
        key: String,
        interval: Duration,
    },
    /// 令牌桶约束，可选为前台流量预留桶容量比例（如 `0.35`）。
    TokenBucket {
        dimension: String,
        key: String,
        rate_per_sec: f64,
        burst: f64,
        cost: f64,
        foreground_reserve_ratio: f64,
    },
    /// 滑动时间窗请求上限约束。
    SlidingWindow {
        dimension: String,
        key: String,
        window: Duration,
        max_requests: u32,
    },
}

impl PacerConstraint {
    pub fn min_interval(
        dimension: impl Into<String>,
        key: impl Into<String>,
        interval: Duration,
    ) -> Self {
        Self::MinInterval {
            dimension: dimension.into(),
            key: key.into(),
            interval,
        }
    }

    pub fn token_bucket(
        dimension: impl Into<String>,
        key: impl Into<String>,
        rate_per_sec: f64,
        burst: f64,
    ) -> Self {
        Self::TokenBucket {
            dimension: dimension.into(),
            key: key.into(),
            rate_per_sec: rate_per_sec.max(0.01),
            burst: burst.max(1.0),
            cost: 1.0,
            foreground_reserve_ratio: 0.35,
        }
    }

    pub fn sliding_window(
        dimension: impl Into<String>,
        key: impl Into<String>,
        window: Duration,
        max_requests: u32,
    ) -> Self {
        Self::SlidingWindow {
            dimension: dimension.into(),
            key: key.into(),
            window: window.max(Duration::from_millis(1)),
            max_requests: max_requests.max(1),
        }
    }

    /// 调整令牌桶的单次消耗权重与前台预留比例。
    #[must_use]
    pub fn with_bucket_options(mut self, cost: f64, foreground_reserve_ratio: f64) -> Self {
        if let Self::TokenBucket {
            cost: target_cost,
            foreground_reserve_ratio: target_ratio,
            ..
        } = &mut self
        {
            *target_cost = cost.max(0.01);
            *target_ratio = foreground_reserve_ratio.clamp(0.0, 0.8);
        }
        self
    }

    pub(super) fn key_pair(&self) -> (String, String) {
        match self {
            Self::MinInterval { dimension, key, .. }
            | Self::TokenBucket { dimension, key, .. }
            | Self::SlidingWindow { dimension, key, .. } => (dimension.clone(), key.clone()),
        }
    }
}

/// 节流门控的单次准入裁决。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PacerDecision {
    Allowed,
    Wait {
        delay: Duration,
        bottleneck: String,
    },
}

/// AIMD 自适应降速与恢复参数（默认值偏保守：降速 30%、下限 20%、每 10s 温和回升 5%）。
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct AimdConfig {
    pub min_scale: f64,
    pub decrease_factor: f64,
    pub increase_step: f64,
    pub recover_interval: Duration,
}

impl Default for AimdConfig {
    fn default() -> Self {
        Self {
            min_scale: 0.2,
            decrease_factor: 0.7,
            increase_step: 0.05,
            recover_interval: Duration::from_secs(10),
        }
    }
}

impl AimdConfig {
    #[must_use]
    pub fn with_min_scale(mut self, min_scale: f64) -> Self {
        self.min_scale = min_scale;
        self
    }

    #[must_use]
    pub fn with_decrease_factor(mut self, decrease_factor: f64) -> Self {
        self.decrease_factor = decrease_factor;
        self
    }

    #[must_use]
    pub fn with_increase_step(mut self, increase_step: f64) -> Self {
        self.increase_step = increase_step;
        self
    }

    #[must_use]
    pub fn with_recover_interval(mut self, recover_interval: Duration) -> Self {
        self.recover_interval = recover_interval;
        self
    }

    pub(super) fn sanitized(self) -> Self {
        Self {
            min_scale: self.min_scale.clamp(0.05, 1.0),
            decrease_factor: self.decrease_factor.clamp(0.1, 0.99),
            increase_step: self.increase_step.clamp(0.01, 0.5),
            recover_interval: self.recover_interval.max(Duration::from_millis(100)),
        }
    }
}
