//! 进程内 GCRA 计数表。governor 的 keyed state 不提供只读查询与按 key 删除，`peek` 与 `clear` 做不到，
//! 所以 handler 内计数自己存理论到达时刻，算法与 Redis 的 Lua 脚本逐项一致。

use super::status::{admit, refunded, status, RateStatus};
use super::{RateLimitError, RateQuota};
use crate::keyed_counter::MAX_KEYS;
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// quota 应是代码里的常量，个数超过上限说明 name 混入了请求数据。
const MAX_QUOTAS: usize = 64;
/// 满表时回收已回满 key 的最小间隔：回收是全表扫描，不能让每个被拒的新 key 都触发一次。
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

pub(super) struct Limiters {
    quotas: Mutex<HashMap<RateQuota, Arc<Mutex<Table>>>>,
    hash: RandomState,
    origin: Instant,
    capacity: usize,
}

/// key 是主体的 64 位 hash，值是理论到达时刻（距 `origin` 的微秒数）。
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

    /// 在同一把锁里把理论到达时刻往回拨 `count` 个发放间隔，最多回到满额；不在表里的 key 已是满额，不新增。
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

    /// 没有这个计数器或 key 时什么也不做，结果同样是额度回满。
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

    /// 新 key 能否进表。满表时回收已回满的 key，间隔内已经回收过就直接按满表拒绝。
    /// 表以 `capacity` 为界，回收后保留已分配的容量：满表的流量下表很快又会长满，缩容只会换来反复重新分配。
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
