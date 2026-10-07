use super::{RateLimitError, RateQuota};
use governor::clock::Clock;
use governor::{DefaultKeyedRateLimiter, Quota, RateLimiter};
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// 每个 quota 最多跟踪的 key 数；满了先回收已回满的 key，仍满时按后端不可用拒绝。
const MAX_KEYS_PER_QUOTA: usize = 65_536;
/// quota 应是代码里的常量，个数超过上限说明 name 混入了请求数据。
const MAX_QUOTAS: usize = 64;

type KeyedLimiter = Arc<DefaultKeyedRateLimiter<u64>>;

/// key 取 64 位 hash 而不是 HTTP 层的 `rate_key_buckets` 个 bucket：按账户限流时 bucket 碰撞会让不同账户共用额度。
#[derive(Default)]
pub(super) struct Limiters {
    quotas: Mutex<HashMap<RateQuota, KeyedLimiter>>,
    hash: RandomState,
}

impl Limiters {
    pub(super) fn check(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        let limiter = self.limiter(quota)?;
        if limiter.len() >= MAX_KEYS_PER_QUOTA {
            limiter.retain_recent();
            limiter.shrink_to_fit();
            if limiter.len() >= MAX_KEYS_PER_QUOTA {
                return Err(RateLimitError::Unavailable);
            }
        }
        let key = self.hash.hash_one(key);
        limiter
            .check_key(&key)
            .map_err(|not_until| RateLimitError::Limited {
                retry_after: not_until.wait_time_from(limiter.clock().now()),
            })
    }

    fn limiter(&self, quota: &RateQuota) -> Result<KeyedLimiter, RateLimitError> {
        let mut quotas = self.quotas.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(limiter) = quotas.get(quota) {
            return Ok(limiter.clone());
        }
        if quotas.len() >= MAX_QUOTAS {
            return Err(RateLimitError::Unavailable);
        }
        let rate = u64::from(quota.requests_per_second());
        let period = Duration::from_nanos(1_000_000_000_u64.div_ceil(rate));
        let governor = Quota::with_period(period)
            .zip(NonZeroU32::new(quota.burst()))
            .map(|(governor, burst)| governor.allow_burst(burst))
            .ok_or(RateLimitError::Unavailable)?;
        let limiter = Arc::new(RateLimiter::keyed(governor));
        quotas.insert(quota.clone(), limiter.clone());
        Ok(limiter)
    }
}
