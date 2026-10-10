use super::{RateLimitError, RateQuota};
use crate::keyed_counter::{CounterReject, KeyedCounter, MAX_KEYS};
use governor::Quota;
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError};

/// quota 应是代码里的常量，个数超过上限说明 name 混入了请求数据。
const MAX_QUOTAS: usize = 64;

pub(super) struct Limiters {
    quotas: Mutex<HashMap<RateQuota, Arc<KeyedCounter>>>,
    hash: RandomState,
    capacity: usize,
}

impl Default for Limiters {
    fn default() -> Self {
        Self::with_capacity(MAX_KEYS)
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
        let key = self.hash.hash_one(key);
        self.counter(quota)?.check(key).map_err(limit_error)
    }

    fn counter(&self, quota: &RateQuota) -> Result<Arc<KeyedCounter>, RateLimitError> {
        let mut quotas = self.quotas.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(counter) = quotas.get(quota) {
            return Ok(counter.clone());
        }
        if quotas.len() >= MAX_QUOTAS {
            return Err(RateLimitError::Unavailable);
        }
        let governor = Quota::with_period(quota.emission())
            .zip(NonZeroU32::new(quota.burst()))
            .map(|(governor, burst)| governor.allow_burst(burst))
            .ok_or(RateLimitError::Unavailable)?;
        let counter = Arc::new(KeyedCounter::new(governor, self.capacity));
        quotas.insert(quota.clone(), counter.clone());
        Ok(counter)
    }
}

fn limit_error(reject: CounterReject) -> RateLimitError {
    match reject {
        CounterReject::Limited(retry_after) => RateLimitError::Limited { retry_after },
        CounterReject::Full => RateLimitError::Unavailable,
    }
}
