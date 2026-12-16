//! 进程内与 Redis 后端共用的 GCRA 额度换算：由理论到达时刻领先当前时刻的微秒差值（`lead`）推导剩余次数与重试等待时间。

use super::{RateLimitError, RateQuota};
use std::time::Duration;

/// [`RateLimiter::peek`](super::RateLimiter::peek)、[`hit`](super::RateLimiter::hit) 或 [`refund`](super::RateLimiter::refund) 返回的当前计数器配额状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateStatus {
    remaining: u32,
    retry_after: Duration,
}

impl RateStatus {
    /// 当前可立即扣减的剩余次数（单次扣减 1），上限为配额的 `burst`。
    pub fn remaining(&self) -> u32 {
        self.remaining
    }

    /// 恢复下一次可用配额前需等待的时长；`remaining > 0` 时恒为 [`Duration::ZERO`]。
    pub fn retry_after(&self) -> Duration {
        self.retry_after
    }

    /// 若 `remaining == 0` 则转换为 [`RateLimitError::Limited`]，便于在 `peek` 后直接用 `?` 短路返回 429。
    pub fn ensure_remaining(self) -> Result<Self, RateLimitError> {
        if self.remaining == 0 {
            return Err(RateLimitError::Limited {
                retry_after: self.retry_after,
            });
        }
        Ok(self)
    }
}

pub(crate) fn emission_micros(emission: Duration) -> u64 {
    let micros = emission.as_nanos().div_ceil(1_000);
    u64::try_from(micros).unwrap_or(u64::MAX)
}

pub(super) fn bounds_raw(emission: Duration, burst: u32) -> (u64, u64) {
    let emission = emission_micros(emission);
    (emission, emission.saturating_mul(u64::from(burst)))
}

fn bounds(quota: &RateQuota) -> (u64, u64) {
    bounds_raw(quota.emission(), quota.burst())
}

pub(super) fn status_raw(emission: Duration, burst: u32, lead: u64) -> RateStatus {
    let (emission_us, tolerance) = bounds_raw(emission, burst);
    let clamped_lead = lead.min(tolerance);
    match tolerance.checked_sub(clamped_lead) {
        Some(room) if room >= emission_us => RateStatus {
            remaining: u32::try_from(room / emission_us)
                .unwrap_or(u32::MAX)
                .min(burst),
            retry_after: Duration::ZERO,
        },
        _ => RateStatus {
            remaining: 0,
            retry_after: Duration::from_micros(
                clamped_lead
                    .saturating_add(emission_us)
                    .saturating_sub(tolerance),
            ),
        },
    }
}

pub(super) fn status(quota: &RateQuota, lead: u64) -> RateStatus {
    status_raw(quota.emission(), quota.burst(), lead)
}

pub(super) fn refunded_raw(emission: Duration, burst: u32, lead: u64, count: u32) -> u64 {
    let (emission_us, tolerance) = bounds_raw(emission, burst);
    lead.min(tolerance)
        .saturating_sub(emission_us.saturating_mul(u64::from(count)))
}

pub(super) fn refunded(quota: &RateQuota, lead: u64, count: u32) -> u64 {
    let (emission, _) = bounds(quota);
    lead.saturating_sub(emission.saturating_mul(u64::from(count)))
}

pub(super) fn admit_raw(
    emission: Duration,
    burst: u32,
    lead: u64,
    cost: u32,
) -> Result<u64, Duration> {
    let (emission_us, tolerance) = bounds_raw(emission, burst);
    // 与 quota.lua 对齐：动态下调配额时将旧 arrival 夹紧在当前 tolerance 窗口内。
    let clamped = lead.min(tolerance);
    let next = clamped.saturating_add(emission_us.saturating_mul(u64::from(cost)));
    match next.checked_sub(tolerance) {
        Some(excess) if excess > 0 => Err(Duration::from_micros(excess)),
        _ => Ok(next),
    }
}

pub(super) fn admit(quota: &RateQuota, lead: u64, cost: u32) -> Result<u64, Duration> {
    let (emission, tolerance) = bounds(quota);
    let next = lead.saturating_add(emission.saturating_mul(u64::from(cost)));
    match next.checked_sub(tolerance) {
        Some(excess) if excess > 0 => Err(Duration::from_micros(excess)),
        _ => Ok(next),
    }
}
