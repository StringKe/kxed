//! 进程内 GCRA 业务计数表，直接维护理论到达时刻以支持只读 [`RateLimiter::peek`](super::RateLimiter::peek)、原子退回与按键清零。

use super::status::{admit, refunded, status, RateStatus};
use super::{RateLimitError, RateQuota};
use crate::security::route_rate::keyed_counter::MAX_KEYS;
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

const MAX_QUOTAS: usize = 64;
const TABLE_SHARDS: usize = 64;
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

pub(super) struct Limiters {
    quotas: RwLock<HashMap<RateQuota, Arc<Table>>>,
    hash: RandomState,
    origin: Instant,
    capacity: usize,
}

struct Table {
    shards: [Mutex<HashMap<u64, u64>>; TABLE_SHARDS],
    entries: AtomicUsize,
    /// 最近一次清理时刻加 1；0 表示尚未清理过。
    swept: AtomicU64,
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
            quotas: RwLock::default(),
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
        let lead = table.lead(key, now);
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
        let lead = table.hit(quota, key, now, cost)?;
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
        let lead = table.refund(quota, key, now, count);
        Ok(status(quota, lead))
    }

    pub(super) fn clear(&self, quota: &RateQuota, key: &str) {
        let key = self.hash.hash_one(key);
        let table = self
            .quotas
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(quota)
            .cloned();
        if let Some(table) = table {
            table.remove(key);
        }
    }

    fn now(&self) -> u64 {
        let elapsed = kxed_core::clock::instant().saturating_duration_since(self.origin);
        u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)
    }

    fn table(&self, quota: &RateQuota) -> Result<Arc<Table>, RateLimitError> {
        if let Some(table) = self
            .quotas
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(quota)
        {
            return Ok(table.clone());
        }
        let mut quotas = self.quotas.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(table) = quotas.get(quota) {
            return Ok(table.clone());
        }
        if quotas.len() >= MAX_QUOTAS {
            return Err(RateLimitError::Unavailable);
        }
        let table = Arc::new(Table::new(self.capacity));
        quotas.insert(quota.clone(), table.clone());
        Ok(table)
    }
}

impl Table {
    fn new(capacity: usize) -> Self {
        Self {
            shards: std::array::from_fn(|_| Mutex::new(HashMap::new())),
            entries: AtomicUsize::new(0),
            swept: AtomicU64::new(0),
            capacity,
        }
    }

    fn shard(&self, key: u64) -> MutexGuard<'_, HashMap<u64, u64>> {
        lock(&self.shards[(key as usize) & (TABLE_SHARDS - 1)])
    }

    fn lead(&self, key: u64, now: u64) -> u64 {
        self.shard(key)
            .get(&key)
            .map_or(0, |arrival| arrival.saturating_sub(now))
    }

    fn hit(&self, quota: &RateQuota, key: u64, now: u64, cost: u32) -> Result<u64, RateLimitError> {
        let mut shard = self.shard(key);
        if let Some(&arrival) = shard.get(&key) {
            let lead = admit(quota, arrival.saturating_sub(now), cost)
                .map_err(|retry_after| RateLimitError::Limited { retry_after })?;
            shard.insert(key, now.saturating_add(lead));
            return Ok(lead);
        }
        if !self.reserve_slot() {
            drop(shard);
            if !self.try_sweep(now) {
                return Err(RateLimitError::Unavailable);
            }
            shard = self.shard(key);
            if let Some(&arrival) = shard.get(&key) {
                let lead = admit(quota, arrival.saturating_sub(now), cost)
                    .map_err(|retry_after| RateLimitError::Limited { retry_after })?;
                shard.insert(key, now.saturating_add(lead));
                return Ok(lead);
            }
            if !self.reserve_slot() {
                return Err(RateLimitError::Unavailable);
            }
        }
        let lead = match admit(quota, 0, cost) {
            Ok(lead) => lead,
            Err(retry_after) => {
                self.entries.fetch_sub(1, Ordering::AcqRel);
                return Err(RateLimitError::Limited { retry_after });
            }
        };
        if shard.insert(key, now.saturating_add(lead)).is_some() {
            self.entries.fetch_sub(1, Ordering::AcqRel);
        }
        Ok(lead)
    }

    fn refund(&self, quota: &RateQuota, key: u64, now: u64, count: u32) -> u64 {
        let mut shard = self.shard(key);
        let current = shard
            .get(&key)
            .map_or(0, |arrival| arrival.saturating_sub(now));
        let lead = refunded(quota, current, count);
        if lead == 0 {
            if shard.remove(&key).is_some() {
                self.entries.fetch_sub(1, Ordering::AcqRel);
            }
        } else if shard.insert(key, now.saturating_add(lead)).is_none() {
            self.entries.fetch_add(1, Ordering::AcqRel);
        }
        lead
    }

    fn remove(&self, key: u64) {
        if self.shard(key).remove(&key).is_some() {
            self.entries.fetch_sub(1, Ordering::AcqRel);
        }
    }

    fn reserve_slot(&self) -> bool {
        let mut count = self.entries.load(Ordering::Acquire);
        while count < self.capacity {
            match self.entries.compare_exchange_weak(
                count,
                count + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(observed) => count = observed,
            }
        }
        false
    }

    /// 满表时按固定时间间隔回收已恢复满额的过期键，保留底层哈希表分配以避免高频流量下反复扩容。
    fn try_sweep(&self, now: u64) -> bool {
        let interval = u64::try_from(SWEEP_INTERVAL.as_micros()).unwrap_or(u64::MAX);
        let stamp = now.saturating_add(1);
        let previous = self.swept.load(Ordering::Acquire);
        if previous != 0 && now.saturating_sub(previous - 1) < interval {
            return false;
        }
        if self
            .swept
            .compare_exchange(previous, stamp, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        let mut removed = 0usize;
        for shard in &self.shards {
            let mut map = lock(shard);
            let before = map.len();
            map.retain(|_, arrival| *arrival > now);
            removed += before - map.len();
        }
        if removed > 0 {
            self.entries.fetch_sub(removed, Ordering::AcqRel);
        }
        self.entries.load(Ordering::Acquire) < self.capacity
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
