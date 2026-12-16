//! 通用多维出站节流门控（`OutboundPacer`）与目标级熔断器（`TargetCircuitBreaker`）。
//! 支持最小间隔、令牌桶（含前台预留份额与上游配额校准）、滑动窗口、429 单调冷却与保守 AIMD 自适应降速。

mod circuit;
mod rule;

pub use circuit::{CircuitBreakerConfig, CircuitPermit, CircuitState, TargetCircuitBreaker};
pub use rule::{AimdConfig, PacerConstraint, PacerDecision, PacerPriority};

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
struct BucketState {
    tokens: f64,
    last_refill: Instant,
}

#[derive(Clone, Debug)]
struct AimdState {
    scale: f64,
    last_recovery: Instant,
}

#[derive(Clone, Debug)]
struct QuotaCap {
    remaining: f64,
    reset_at: Instant,
}

#[derive(Default)]
struct PacerInner {
    cooldowns: HashMap<(String, String), Instant>,
    next_ready: HashMap<(String, String), Instant>,
    buckets: HashMap<(String, String), BucketState>,
    windows: HashMap<(String, String), VecDeque<Instant>>,
    aimd: HashMap<(String, String), AimdState>,
    quota_caps: HashMap<(String, String), QuotaCap>,
}

/// 进程内多维出站节流门控：所有维度采用两阶段原子预检与扣减（任一维度受阻则全都不扣减）。
pub struct OutboundPacer {
    aimd: AimdConfig,
    inner: Mutex<PacerInner>,
}

impl Default for OutboundPacer {
    fn default() -> Self {
        Self::new()
    }
}

impl OutboundPacer {
    /// 使用保守 AIMD 默认参数构造出站节流门控。
    pub fn new() -> Self {
        Self::with_aimd(AimdConfig::default())
    }

    /// 使用自定义 AIMD 参数构造出站节流门控。
    pub fn with_aimd(aimd: AimdConfig) -> Self {
        Self {
            aimd: aimd.sanitized(),
            inner: Mutex::new(PacerInner::default()),
        }
    }

    /// 原子检查并扣减全部维度约束；任一维度需等待时返回最晚等待时长且不扣减任何维度配额。
    pub fn try_acquire(
        &self,
        constraints: &[PacerConstraint],
        priority: PacerPriority,
    ) -> PacerDecision {
        self.try_acquire_at(constraints, priority, Instant::now())
    }

    /// 按显式时刻执行两阶段原子预检与扣减，便于确定性测试。
    pub fn try_acquire_at(
        &self,
        constraints: &[PacerConstraint],
        priority: PacerPriority,
        now: Instant,
    ) -> PacerDecision {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut worst: Option<(Duration, String)> = None;

        for constraint in constraints {
            let key = constraint.key_pair();
            let label = format!("{}:{}", key.0, key.1);
            if let Some(&until) = guard.cooldowns.get(&key) {
                if until > now {
                    record_wait(&mut worst, until.duration_since(now), &label);
                }
            }
            if let Some(cap) = guard.quota_caps.get(&key) {
                if cap.reset_at > now && cap.remaining < 1.0 {
                    record_wait(&mut worst, cap.reset_at.duration_since(now), &label);
                }
            }
            let scale = guard.aimd.get(&key).map_or(1.0, |s| s.scale);
            if let Some(delay) = check_constraint(&mut guard, constraint, priority, scale, now) {
                record_wait(&mut worst, delay, &label);
            }
        }

        if let Some((delay, bottleneck)) = worst {
            return PacerDecision::Wait { delay, bottleneck };
        }

        for constraint in constraints {
            let key = constraint.key_pair();
            if let Some(cap) = guard.quota_caps.get_mut(&key) {
                if cap.reset_at > now {
                    cap.remaining = (cap.remaining - 1.0).max(0.0);
                } else {
                    guard.quota_caps.remove(&key);
                }
            }
            let scale = guard.aimd.get(&key).map_or(1.0, |s| s.scale);
            commit_constraint(&mut guard, constraint, scale, now);
        }
        PacerDecision::Allowed
    }

    /// 异步排队等待直到所有维度放行；超出 `max_wait` 时返回还需等待的时长。
    pub async fn wait_turn(
        &self,
        constraints: &[PacerConstraint],
        priority: PacerPriority,
        max_wait: Option<Duration>,
    ) -> Result<(), Duration> {
        let deadline = max_wait.map(|limit| Instant::now() + limit);
        loop {
            match self.try_acquire(constraints, priority) {
                PacerDecision::Allowed => return Ok(()),
                PacerDecision::Wait { delay, .. } => {
                    if let Some(limit) = deadline {
                        let remaining = limit.saturating_duration_since(Instant::now());
                        if remaining.is_zero() || delay > remaining {
                            return Err(delay);
                        }
                    }
                    tokio::time::sleep(delay.max(Duration::from_millis(1))).await;
                }
            }
        }
    }

    /// 记录上游 429 / 限流冷却：单调推进冷却截止时刻（只向更晚推进）并触发 AIMD 乘性降速。
    pub fn record_cooldown(&self, dimension: &str, key: &str, retry_after: Duration) {
        self.record_cooldown_at(dimension, key, retry_after, Instant::now());
    }

    pub fn record_cooldown_at(
        &self,
        dimension: &str,
        key: &str,
        retry_after: Duration,
        now: Instant,
    ) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let pair = (dimension.to_owned(), key.to_owned());
        if !retry_after.is_zero() {
            let target = now + retry_after;
            guard
                .cooldowns
                .entry(pair.clone())
                .and_modify(|existing| {
                    if target > *existing {
                        *existing = target;
                    }
                })
                .or_insert(target);
        }
        let aimd = &self.aimd;
        guard
            .aimd
            .entry(pair)
            .and_modify(|state| {
                state.scale = (state.scale * aimd.decrease_factor).max(aimd.min_scale);
                state.last_recovery = now;
            })
            .or_insert(AimdState {
                scale: aimd.decrease_factor.max(aimd.min_scale),
                last_recovery: now,
            });
    }

    /// 记录一次成功出站调用：按 `recover_interval` 温和加性回升 AIMD 速率系数直至 `1.0`。
    pub fn record_success(&self, dimension: &str, key: &str) {
        self.record_success_at(dimension, key, Instant::now());
    }

    pub fn record_success_at(&self, dimension: &str, key: &str, now: Instant) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let pair = (dimension.to_owned(), key.to_owned());
        if let Some(state) = guard.aimd.get_mut(&pair) {
            if state.scale < 1.0 && now.duration_since(state.last_recovery) >= self.aimd.recover_interval {
                state.scale = (state.scale + self.aimd.increase_step).min(1.0);
                state.last_recovery = now;
            }
        }
    }

    /// 校准上游剩余配额（只收紧不抬高，防乱序响应错误拉升本地额度）。
    pub fn calibrate_quota(
        &self,
        dimension: &str,
        key: &str,
        remaining: f64,
        reset_after: Duration,
    ) {
        self.calibrate_quota_at(dimension, key, remaining, reset_after, Instant::now());
    }

    pub fn calibrate_quota_at(
        &self,
        dimension: &str,
        key: &str,
        remaining: f64,
        reset_after: Duration,
        now: Instant,
    ) {
        if reset_after.is_zero() {
            return;
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let pair = (dimension.to_owned(), key.to_owned());
        let reset_at = now + reset_after;
        let clamped = remaining.max(0.0);
        match guard.quota_caps.get_mut(&pair) {
            Some(existing) if existing.reset_at > now => {
                // 同窗口只收紧剩余量，不因乱序回包抬高配额。
                let diff = if reset_at >= existing.reset_at {
                    reset_at.duration_since(existing.reset_at)
                } else {
                    existing.reset_at.duration_since(reset_at)
                };
                if diff <= Duration::from_secs(1) {
                    existing.remaining = existing.remaining.min(clamped);
                    existing.reset_at = existing.reset_at.max(reset_at);
                } else if reset_at > existing.reset_at {
                    existing.remaining = clamped;
                    existing.reset_at = reset_at;
                }
            }
            _ => {
                guard.quota_caps.insert(
                    pair,
                    QuotaCap {
                        remaining: clamped,
                        reset_at,
                    },
                );
            }
        }
    }

    /// 读取指定维度的当前 AIMD 速率系数（`min_scale..=1.0`）。
    pub fn current_scale(&self, dimension: &str, key: &str) -> f64 {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .aimd
            .get(&(dimension.to_owned(), key.to_owned()))
            .map_or(1.0, |s| s.scale)
    }
}

fn record_wait(worst: &mut Option<(Duration, String)>, delay: Duration, label: &str) {
    let replace = match worst {
        None => true,
        Some((current, _)) => delay > *current,
    };
    if replace {
        *worst = Some((delay, label.to_owned()));
    }
}

fn check_constraint(
    inner: &mut PacerInner,
    constraint: &PacerConstraint,
    priority: PacerPriority,
    scale: f64,
    now: Instant,
) -> Option<Duration> {
    let key = constraint.key_pair();
    match constraint {
        PacerConstraint::MinInterval { interval, .. } => {
            if interval.is_zero() {
                return None;
            }
            let next = inner.next_ready.get(&key).copied().unwrap_or(now);
            (next > now).then(|| next.duration_since(now))
        }
        PacerConstraint::TokenBucket {
            rate_per_sec,
            burst,
            cost,
            foreground_reserve_ratio,
            ..
        } => {
            let eff_rate = (*rate_per_sec * scale).max(0.01);
            let cap = (*burst).max(*cost).max(1.0);
            let current = match inner.buckets.get(&key) {
                Some(bucket) => {
                    let elapsed = now.duration_since(bucket.last_refill).as_secs_f64();
                    (bucket.tokens + elapsed * eff_rate).min(cap)
                }
                None => cap,
            };
            let reserve = match priority {
                PacerPriority::Foreground => 0.0,
                PacerPriority::Background if cap >= 2.0 && *foreground_reserve_ratio > 0.0 => {
                    (cap * foreground_reserve_ratio.clamp(0.0, 0.8))
                        .ceil()
                        .clamp(1.0, cap - 1.0)
                }
                PacerPriority::Background => 0.0,
            };
            let needed = *cost + reserve;
            if current + 1e-9 >= needed {
                None
            } else {
                let deficit = (needed - current).max(0.0);
                Some(Duration::from_secs_f64((deficit / eff_rate).max(0.001)))
            }
        }
        PacerConstraint::SlidingWindow {
            window,
            max_requests,
            ..
        } => {
            let max_eff = ((*max_requests as f64) * scale).floor().max(1.0) as usize;
            let entries = inner.windows.entry(key).or_default();
            while entries
                .front()
                .is_some_and(|&ts| now.duration_since(ts) >= *window)
            {
                entries.pop_front();
            }
            if entries.len() < max_eff {
                None
            } else {
                let oldest = *entries.front().expect("non-empty window");
                let elapsed = now.duration_since(oldest);
                Some(window.saturating_sub(elapsed).max(Duration::from_millis(1)))
            }
        }
    }
}

fn commit_constraint(
    inner: &mut PacerInner,
    constraint: &PacerConstraint,
    scale: f64,
    now: Instant,
) {
    let key = constraint.key_pair();
    match constraint {
        PacerConstraint::MinInterval { interval, .. } => {
            let eff_ms = (interval.as_secs_f64() / scale.max(0.01)).max(0.0);
            let eff_interval = Duration::from_secs_f64(eff_ms);
            inner.next_ready.insert(key, now + eff_interval);
        }
        PacerConstraint::TokenBucket {
            rate_per_sec,
            burst,
            cost,
            ..
        } => {
            let eff_rate = (*rate_per_sec * scale).max(0.01);
            let cap = (*burst).max(*cost).max(1.0);
            let current = match inner.buckets.get(&key) {
                Some(bucket) => {
                    let elapsed = now.duration_since(bucket.last_refill).as_secs_f64();
                    (bucket.tokens + elapsed * eff_rate).min(cap)
                }
                None => cap,
            };
            inner.buckets.insert(
                key,
                BucketState {
                    tokens: (current - *cost).max(0.0),
                    last_refill: now,
                },
            );
        }
        PacerConstraint::SlidingWindow { window, .. } => {
            let entries = inner.windows.entry(key).or_default();
            while entries
                .front()
                .is_some_and(|&ts| now.duration_since(ts) >= *window)
            {
                entries.pop_front();
            }
            entries.push_back(now);
        }
    }
}
