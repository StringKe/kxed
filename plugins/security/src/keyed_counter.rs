//! 进程内按 64 位 key hash 计数的 GCRA 表，供 HTTP 分档限流使用，不同主体不共用额度。

use governor::clock::Clock;
use governor::middleware::NoOpMiddleware;
use governor::nanos::Nanos;
use governor::state::keyed::{DashMapStateStore, ShrinkableKeyedStateStore};
use governor::state::StateStore;
use governor::{Quota, RateLimiter};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 每张表最多跟踪的 key 数；满了只拒绝新 key，已跟踪的 key 照常计数。
pub(crate) const MAX_KEYS: usize = 65_536;
/// 满表时回收已回满 key 的最小间隔：回收是全表扫描，不能让每个被拒的新 key 都触发一次。
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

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

/// 读 `kxed_core::clock::instant`，测试里前移的时钟让分档限流的额度照常回补。
#[derive(Clone, Copy, Debug, Default)]
struct AppClock;

impl Clock for AppClock {
    type Instant = Instant;

    fn now(&self) -> Instant {
        kxed_core::clock::instant()
    }
}

/// 一次判定没有放行的原因。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CounterReject {
    Limited(Duration),
    /// 表已满且回收后仍满，这个 key 不在表中。
    Full,
}

pub(crate) struct KeyedCounter {
    limiter: RateLimiter<u64, SharedKeys, AppClock, NoOpMiddleware<Instant>>,
    keys: SharedKeys,
    swept: Mutex<Option<Instant>>,
    capacity: usize,
}

impl KeyedCounter {
    pub(crate) fn new(quota: Quota, capacity: usize) -> Self {
        let keys = SharedKeys::default();
        Self {
            limiter: RateLimiter::new(quota, keys.clone(), AppClock),
            keys,
            swept: Mutex::new(None),
            capacity,
        }
    }

    pub(crate) fn check(&self, key: u64) -> Result<(), CounterReject> {
        if !self.keys.0.contains_key(&key) && !self.admits_new_key() {
            return Err(CounterReject::Full);
        }
        self.limiter.check_key(&key).map_err(|not_until| {
            CounterReject::Limited(not_until.wait_time_from(self.limiter.clock().now()))
        })
    }

    /// 新 key 能否进表。间隔内已经回收过就直接按满表拒绝。
    fn admits_new_key(&self) -> bool {
        if self.keys.0.len() < self.capacity {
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
        self.keys.0.len() < self.capacity
    }
}
