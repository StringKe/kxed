use super::{RateLimitError, RateQuota};
use governor::clock::{Clock, DefaultClock};
use governor::nanos::Nanos;
use governor::state::keyed::{DashMapStateStore, ShrinkableKeyedStateStore};
use governor::state::StateStore;
use governor::{Quota, RateLimiter};
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 每个 quota 最多跟踪的 key 数；满了只拒绝新 key，已跟踪的 key 照常计数。
const MAX_KEYS_PER_QUOTA: usize = 65_536;
/// 满表时回收已回满 key 的最小间隔：回收是全表扫描，不能让每个被拒的新 key 都触发一次。
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);
/// quota 应是代码里的常量，个数超过上限说明 name 混入了请求数据。
const MAX_QUOTAS: usize = 64;

/// 与 governor 共用同一张表：governor 不提供 key 存在性查询，满表时要靠它区分已跟踪的 key。
#[derive(Clone, Default)]
struct SharedKeys(Arc<DashMapStateStore<u64>>);

impl StateStore for SharedKeys {
    type Key = u64;

    fn measure_and_replace<T, F, E>(&self, key: &u64, f: F) -> Result<T, E>
    where
        F: Fn(Option<Nanos>) -> Result<(T, Nanos), E>,
    {
        self.0.measure_and_replace(key, f)
    }
}

impl ShrinkableKeyedStateStore<u64> for SharedKeys {
    fn retain_recent(&self, drop_below: Nanos) {
        ShrinkableKeyedStateStore::retain_recent(&*self.0, drop_below);
    }

    fn shrink_to_fit(&self) {
        self.0.shrink_to_fit();
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

struct Counter {
    limiter: RateLimiter<u64, SharedKeys, DefaultClock>,
    keys: SharedKeys,
    swept: Mutex<Option<Instant>>,
}

impl Counter {
    /// 新 key 能否进表。间隔内已经回收过就直接按满表拒绝。
    fn admits_new_key(&self, capacity: usize) -> bool {
        if self.keys.0.len() < capacity {
            return true;
        }
        let mut swept = self.swept.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if swept.is_some_and(|last| now.duration_since(last) < SWEEP_INTERVAL) {
            return false;
        }
        *swept = Some(now);
        self.limiter.retain_recent();
        self.limiter.shrink_to_fit();
        self.keys.0.len() < capacity
    }
}

/// key 取 64 位 hash 而不是 HTTP 层的 `rate_key_buckets` 个 bucket：按账户限流时 bucket 碰撞会让不同账户共用额度。
pub(super) struct Limiters {
    quotas: Mutex<HashMap<RateQuota, Arc<Counter>>>,
    hash: RandomState,
    capacity: usize,
}

impl Default for Limiters {
    fn default() -> Self {
        Self::with_capacity(MAX_KEYS_PER_QUOTA)
    }
}

impl Limiters {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        Self {
            quotas: Mutex::default(),
            hash: RandomState::new(),
            capacity,
        }
    }

    pub(super) fn check(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        let counter = self.counter(quota)?;
        let key = self.hash.hash_one(key);
        if !counter.keys.0.contains_key(&key) && !counter.admits_new_key(self.capacity) {
            return Err(RateLimitError::Unavailable);
        }
        counter
            .limiter
            .check_key(&key)
            .map_err(|not_until| RateLimitError::Limited {
                retry_after: not_until.wait_time_from(counter.limiter.clock().now()),
            })
    }

    fn counter(&self, quota: &RateQuota) -> Result<Arc<Counter>, RateLimitError> {
        let mut quotas = self.quotas.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(counter) = quotas.get(quota) {
            return Ok(counter.clone());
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
        let keys = SharedKeys::default();
        let counter = Arc::new(Counter {
            limiter: RateLimiter::new(governor, keys.clone(), DefaultClock::default()),
            keys,
            swept: Mutex::new(None),
        });
        quotas.insert(quota.clone(), counter.clone());
        Ok(counter)
    }
}
