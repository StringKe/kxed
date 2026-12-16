use super::status::{admit, admit_raw, refunded, refunded_raw};
use super::{RateLimitError, RateQuota};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const TABLE_SHARDS: usize = 64;
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

pub(super) struct Table {
    shards: [Mutex<HashMap<u64, u64>>; TABLE_SHARDS],
    entries: AtomicUsize,
    /// 最近一次清理时刻加 1；0 表示尚未清理过。
    swept: AtomicU64,
    capacity: usize,
}

impl Table {
    pub(super) fn new(capacity: usize) -> Self {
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

    pub(super) fn lead(&self, key: u64, now: u64) -> u64 {
        self.shard(key)
            .get(&key)
            .map_or(0, |arrival| arrival.saturating_sub(now))
    }

    pub(super) fn hit(
        &self,
        quota: &RateQuota,
        key: u64,
        now: u64,
        cost: u32,
    ) -> Result<u64, RateLimitError> {
        self.hit_with(key, now, |lead| admit(quota, lead, cost))
    }

    pub(super) fn hit_raw(
        &self,
        emission: Duration,
        burst: u32,
        key: u64,
        now: u64,
        cost: u32,
    ) -> Result<u64, RateLimitError> {
        self.hit_with(key, now, |lead| admit_raw(emission, burst, lead, cost))
    }

    fn hit_with(
        &self,
        key: u64,
        now: u64,
        admit_fn: impl Fn(u64) -> Result<u64, Duration>,
    ) -> Result<u64, RateLimitError> {
        let mut shard = self.shard(key);
        if let Some(&arrival) = shard.get(&key) {
            let lead = admit_fn(arrival.saturating_sub(now))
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
                let lead = admit_fn(arrival.saturating_sub(now))
                    .map_err(|retry_after| RateLimitError::Limited { retry_after })?;
                shard.insert(key, now.saturating_add(lead));
                return Ok(lead);
            }
            if !self.reserve_slot() {
                return Err(RateLimitError::Unavailable);
            }
        }
        let lead = match admit_fn(0) {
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

    pub(super) fn refund(&self, quota: &RateQuota, key: u64, now: u64, count: u32) -> u64 {
        self.refund_with(key, now, |current| refunded(quota, current, count))
    }

    pub(super) fn refund_raw(
        &self,
        emission: Duration,
        burst: u32,
        key: u64,
        now: u64,
        count: u32,
    ) -> u64 {
        self.refund_with(key, now, |current| {
            refunded_raw(emission, burst, current, count)
        })
    }

    fn refund_with(&self, key: u64, now: u64, refund_fn: impl Fn(u64) -> u64) -> u64 {
        let mut shard = self.shard(key);
        let current = shard
            .get(&key)
            .map_or(0, |arrival| arrival.saturating_sub(now));
        let lead = refund_fn(current);
        if lead == 0 {
            if shard.remove(&key).is_some() {
                self.entries.fetch_sub(1, Ordering::AcqRel);
            }
        } else if shard.insert(key, now.saturating_add(lead)).is_none() {
            self.entries.fetch_add(1, Ordering::AcqRel);
        }
        lead
    }

    pub(super) fn remove(&self, key: u64) {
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
