//! 进程内 GCRA 业务计数表，直接维护理论到达时刻以支持只读 [`RateLimiter::peek`](super::RateLimiter::peek)、原子退回与按键清零。

use super::status::{admit, refunded, status, RateStatus};
use super::{RateLimitError, RateQuota};
use crate::security::route_rate::keyed_counter::MAX_KEYS;
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const MAX_QUOTAS: usize = 64;
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

pub(super) struct Limiters {
    quotas: Mutex<HashMap<RateQuota, Arc<Mutex<Table>>>>,
    hash: RandomState,
    origin: Instant,
    capacity: usize,
}

#[derive(Default)]
struct Table {
    arrivals: HashMap<u64, u64>,
    swept: Option<u64>,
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
            origin: kxed_core::clock::instant(),
            capacity,
        }
    }

    #[cfg(test)]
    pub(super) fn check(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        self.hit(quota, key, 1).map(drop)
    }

    pub(super) fn peek(&self, quota: &RateQuota, key: &str) -> Result<RateStatus, RateLimitError> {
        let key = self.hash.hash_one(key);
        let table = self.table(quota)?;
        let now = self.now();
        let lead = lock(&table).lead(key, now);
        Ok(status(quota, lead))
    }

    pub(super) fn hit(
        &self,
        quota: &RateQuota,
        key: &str,
        cost: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let key = self.hash.hash_one(key);
        let table = self.table(quota)?;
        let now = self.now();
        let mut table = lock(&table);
        if !table.arrivals.contains_key(&key) && !table.admits_new_key(now, self.capacity) {
            return Err(RateLimitError::Unavailable);
        }
        let lead = admit(quota, table.lead(key, now), cost)
            .map_err(|retry_after| RateLimitError::Limited { retry_after })?;
        table.arrivals.insert(key, now.saturating_add(lead));
        Ok(status(quota, lead))
    }

    pub(super) fn refund(
        &self,
        quota: &RateQuota,
        key: &str,
        count: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let key = self.hash.hash_one(key);
        let table = self.table(quota)?;
        let now = self.now();
        let mut table = lock(&table);
        let lead = refunded(quota, table.lead(key, now), count);
        if lead == 0 {
            table.arrivals.remove(&key);
        } else {
            table.arrivals.insert(key, now.saturating_add(lead));
        }
        Ok(status(quota, lead))
    }

    pub(super) fn clear(&self, quota: &RateQuota, key: &str) {
        let key = self.hash.hash_one(key);
        let table = lock(&self.quotas).get(quota).cloned();
        if let Some(table) = table {
            lock(&table).arrivals.remove(&key);
        }
    }

    fn now(&self) -> u64 {
        let elapsed = kxed_core::clock::instant().saturating_duration_since(self.origin);
        u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)
    }

    fn table(&self, quota: &RateQuota) -> Result<Arc<Mutex<Table>>, RateLimitError> {
        let mut quotas = lock(&self.quotas);
        if let Some(table) = quotas.get(quota) {
            return Ok(table.clone());
        }
        if quotas.len() >= MAX_QUOTAS {
            return Err(RateLimitError::Unavailable);
        }
        let table = Arc::new(Mutex::default());
        quotas.insert(quota.clone(), table.clone());
        Ok(table)
    }
}

impl Table {
    fn lead(&self, key: u64, now: u64) -> u64 {
        self.arrivals
            .get(&key)
            .map_or(0, |arrival| arrival.saturating_sub(now))
    }

    /// 满表时按固定时间间隔回收已恢复满额的过期键，保留底层哈希表分配以避免高频流量下反复扩容。
    fn admits_new_key(&mut self, now: u64, capacity: usize) -> bool {
        if self.arrivals.len() < capacity {
            return true;
        }
        let interval = u64::try_from(SWEEP_INTERVAL.as_micros()).unwrap_or(u64::MAX);
        if self
            .swept
            .is_some_and(|last| now.saturating_sub(last) < interval)
        {
            return false;
        }
        self.swept = Some(now);
        self.arrivals.retain(|_, arrival| *arrival > now);
        self.arrivals.len() < capacity
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
