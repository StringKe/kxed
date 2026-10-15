//! 两个后端共用的 GCRA 换算：计数器只存理论到达时刻，额度与等待都由它领先当前时刻的微秒数（lead）算出。

use super::{RateLimitError, RateQuota};
use std::time::Duration;

/// 一次 `peek` 或 `hit` 之后计数器的额度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateStatus {
    remaining: u32,
    retry_after: Duration,
}

impl RateStatus {
    /// 现在还能扣的次数（每次扣 1），最多为 `burst`。
    pub fn remaining(&self) -> u32 {
        self.remaining
    }

    /// 下一次能扣到额度前要等的时间；`remaining` 大于 0 时为 0。
    pub fn retry_after(&self) -> Duration {
        self.retry_after
    }

    /// 额度用完时转成 `Limited`，`?` 之后即 429 加 `Retry-After`；用于 `peek` 之后决定是否继续。
    pub fn ensure_remaining(self) -> Result<Self, RateLimitError> {
        if self.remaining == 0 {
            return Err(RateLimitError::Limited {
                retry_after: self.retry_after,
            });
        }
        Ok(self)
    }
}

/// 按微秒计时，向上取整保证不比配置多放行；Redis 的 Lua 脚本用同一个换算。
pub(crate) fn emission_micros(emission: Duration) -> u64 {
    let micros = emission.as_nanos().div_ceil(1_000);
    u64::try_from(micros).unwrap_or(u64::MAX)
}

fn bounds(quota: &RateQuota) -> (u64, u64) {
    let emission = emission_micros(quota.emission());
    (emission, emission.saturating_mul(u64::from(quota.burst())))
}

pub(super) fn status(quota: &RateQuota, lead: u64) -> RateStatus {
    let (emission, tolerance) = bounds(quota);
    match tolerance.checked_sub(lead) {
        Some(room) if room >= emission => RateStatus {
            remaining: u32::try_from(room / emission)
                .unwrap_or(u32::MAX)
                .min(quota.burst()),
            retry_after: Duration::ZERO,
        },
        _ => RateStatus {
            remaining: 0,
            retry_after: Duration::from_micros(
                lead.saturating_add(emission).saturating_sub(tolerance),
            ),
        },
    }
}

/// 退回 `count` 次后的 lead，最少为 0，即额度回满。
pub(super) fn refunded(quota: &RateQuota, lead: u64, count: u32) -> u64 {
    let (emission, _) = bounds(quota);
    lead.saturating_sub(emission.saturating_mul(u64::from(count)))
}

/// 扣 `cost` 次放得下时返回扣后的 lead，放不下时返回要等的时间且不扣；`cost` 为 0 只读。
pub(super) fn admit(quota: &RateQuota, lead: u64, cost: u32) -> Result<u64, Duration> {
    let (emission, tolerance) = bounds(quota);
    let next = lead.saturating_add(emission.saturating_mul(u64::from(cost)));
    match next.checked_sub(tolerance) {
        Some(excess) if excess > 0 => Err(Duration::from_micros(excess)),
        _ => Ok(next),
    }
}
