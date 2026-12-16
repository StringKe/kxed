//! 出站节流门控内部约束评估与扣减引擎。

use super::rule::{PacerConstraint, PacerPriority};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub(super) struct BucketState {
    pub tokens: f64,
    pub last_refill: Instant,
}

#[derive(Clone, Debug)]
pub(super) struct AimdState {
    pub scale: f64,
    pub last_recovery: Instant,
}

#[derive(Clone, Debug)]
pub(super) struct QuotaCap {
    pub remaining: f64,
    pub reset_at: Instant,
}

#[derive(Default)]
pub(super) struct PacerInner {
    pub cooldowns: HashMap<(String, String), Instant>,
    pub next_ready: HashMap<(String, String), Instant>,
    pub buckets: HashMap<(String, String), BucketState>,
    pub windows: HashMap<(String, String), VecDeque<Instant>>,
    pub aimd: HashMap<(String, String), AimdState>,
    pub quota_caps: HashMap<(String, String), QuotaCap>,
}

pub(super) fn record_wait(worst: &mut Option<(Duration, String)>, delay: Duration, label: &str) {
    let replace = match worst {
        None => true,
        Some((current, _)) => delay > *current,
    };
    if replace {
        *worst = Some((delay, label.to_owned()));
    }
}

pub(super) fn check_constraint(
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

pub(super) fn commit_constraint(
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
