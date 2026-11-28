//! 进程内后端：每条记录带写入时定下的绝对期限，`time_to_idle` 只在读取时续期且不越过它，与 Redis 后端同一语义。

mod sorted;

use crate::cache::lock::LocalLocks;
use crate::cache::{CacheError, CacheKey, CacheValue};
use moka::ops::compute::{CompResult, Op};
use moka::Expiry;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) type LocalCache = moka::future::Cache<CacheKey, Entry>;

#[derive(Clone)]
pub(crate) struct Entry {
    slot: Slot,
    deadline: Option<Instant>,
}

/// 计数与普通值共用 key：Redis 上计数是不带头的整数串，`get` 按未命中处理，这里保持同样结论。
#[derive(Clone)]
enum Slot {
    Value(CacheValue),
    Counter(i64),
}

impl Entry {
    pub(crate) fn value(value: CacheValue, live: Option<Duration>) -> Self {
        Self {
            slot: Slot::Value(value),
            deadline: deadline(live),
        }
    }

    pub(crate) fn payload_len(&self) -> usize {
        match &self.slot {
            Slot::Value(value) => value.len(),
            Slot::Counter(_) => size_of::<i64>(),
        }
    }

    fn remaining(&self, at: Instant) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(at))
    }
}

/// 超出 `Instant` 可表示范围的期限按不过期处理，配置上限已把它限制在 Moka 能接受的范围内。
fn deadline(live: Option<Duration>) -> Option<Instant> {
    live.and_then(|live| Instant::now().checked_add(live))
}

fn earliest(first: Option<Duration>, second: Option<Duration>) -> Option<Duration> {
    match (first, second) {
        (Some(first), Some(second)) => Some(first.min(second)),
        (first, None) => first,
        (None, second) => second,
    }
}

pub(crate) struct LocalExpiry {
    pub(crate) idle: Option<Duration>,
}

impl LocalExpiry {
    /// 计数不参与空闲续期：Redis 计数的期限只在创建时设一次。
    fn after_write(&self, entry: &Entry, at: Instant) -> Option<Duration> {
        let idle = match entry.slot {
            Slot::Value(_) => self.idle,
            Slot::Counter(_) => None,
        };
        earliest(entry.remaining(at), idle)
    }
}

impl Expiry<CacheKey, Entry> for LocalExpiry {
    fn expire_after_create(&self, _: &CacheKey, entry: &Entry, at: Instant) -> Option<Duration> {
        self.after_write(entry, at)
    }

    fn expire_after_update(
        &self,
        _: &CacheKey,
        entry: &Entry,
        at: Instant,
        _: Option<Duration>,
    ) -> Option<Duration> {
        self.after_write(entry, at)
    }

    fn expire_after_read(
        &self,
        _: &CacheKey,
        entry: &Entry,
        at: Instant,
        current: Option<Duration>,
        _: Instant,
    ) -> Option<Duration> {
        match (&entry.slot, self.idle) {
            (Slot::Value(_), Some(_)) => self.after_write(entry, at),
            _ => current,
        }
    }
}

#[derive(Clone)]
pub(crate) struct LocalBackend {
    pub(crate) cache: Arc<LocalCache>,
    pub(crate) locks: Arc<LocalLocks>,
    pub(crate) sorted: Arc<sorted::LocalSorted>,
    max_bytes: u64,
    live: Option<Duration>,
}

impl LocalBackend {
    pub(crate) fn new(cache: Arc<LocalCache>, max_bytes: u64, live: Option<Duration>) -> Self {
        Self {
            cache,
            locks: Arc::default(),
            sorted: Arc::default(),
            max_bytes,
            live,
        }
    }

    fn fits(&self, key: &str, value: &[u8]) -> bool {
        (key.len() + value.len()) as u64 <= self.max_bytes
    }

    pub(crate) async fn get(&self, key: &str) -> Option<CacheValue> {
        match self.cache.get(key).await?.slot {
            Slot::Value(value) => Some(value),
            Slot::Counter(_) => None,
        }
    }

    pub(crate) async fn insert(
        &self,
        key: CacheKey,
        value: CacheValue,
        ttl: Option<Duration>,
    ) -> Result<(), CacheError> {
        if !self.fits(&key, &value) {
            self.cache.invalidate(&key).await;
            return Err(CacheError::ValueTooLarge);
        }
        let entry = Entry::value(value, ttl.or(self.live));
        self.cache.insert(key, entry).await;
        Ok(())
    }

    pub(crate) async fn insert_if_absent(
        &self,
        key: CacheKey,
        value: CacheValue,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        if !self.fits(&key, &value) {
            return Err(CacheError::ValueTooLarge);
        }
        let entry = Entry::value(value, Some(ttl));
        let stored = self.cache.entry(key).or_insert_with(async { entry }).await;
        Ok(stored.is_fresh())
    }

    /// 同一 key 上的计算由 Moka 的 key 级锁串行，并发累加不丢失；已有计数保留创建时的期限。
    pub(crate) async fn increment(
        &self,
        key: CacheKey,
        delta: i64,
        ttl: Duration,
    ) -> Result<i64, CacheError> {
        let mut outcome = Err(CacheError::NotACounter);
        self.cache
            .entry(key)
            .and_compute_with(|current| {
                let op = match current.map(moka::Entry::into_value) {
                    None => {
                        outcome = Ok(delta);
                        Op::Put(Entry {
                            slot: Slot::Counter(delta),
                            deadline: deadline(Some(ttl)),
                        })
                    }
                    Some(Entry {
                        slot: Slot::Counter(count),
                        deadline,
                    }) => match count.checked_add(delta) {
                        Some(next) => {
                            outcome = Ok(next);
                            Op::Put(Entry {
                                slot: Slot::Counter(next),
                                deadline,
                            })
                        }
                        None => Op::Nop,
                    },
                    Some(_) => Op::Nop,
                };
                std::future::ready(op)
            })
            .await;
        outcome
    }

    /// 值存在且未到期时把绝对期限改为 `ttl`；计数与缺失的 key 不动。
    pub(crate) async fn touch(&self, key: &str, ttl: Duration) -> bool {
        let result = self
            .cache
            .entry(CacheKey::from(key))
            .and_compute_with(|current| {
                let op = match current.map(moka::Entry::into_value) {
                    Some(Entry {
                        slot: slot @ Slot::Value(_),
                        ..
                    }) => Op::Put(Entry {
                        slot,
                        deadline: deadline(Some(ttl)),
                    }),
                    _ => Op::Nop,
                };
                std::future::ready(op)
            })
            .await;
        matches!(result, CompResult::ReplacedWith(_))
    }

    pub(crate) async fn invalidate(&self, key: &str) {
        self.cache.invalidate(key).await;
    }

    pub(crate) async fn remove_if_equal(&self, key: &str, expected: &[u8]) -> bool {
        let removed = self
            .cache
            .entry(CacheKey::from(key))
            .and_compute_with(|current| {
                let same = current.map(moka::Entry::into_value).is_some_and(
                    |entry| matches!(entry.slot, Slot::Value(ref value) if **value == *expected),
                );
                std::future::ready(if same { Op::Remove } else { Op::Nop })
            })
            .await;
        matches!(removed, CompResult::Removed(_))
    }

    /// 比较与写入在 key 级锁内完成；计数与缺失的 key 按不存在处理。
    pub(crate) async fn compare_and_swap(
        &self,
        key: CacheKey,
        expected: Option<&[u8]>,
        value: CacheValue,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        if !self.fits(&key, &value) {
            return Err(CacheError::ValueTooLarge);
        }
        let entry = Entry::value(value, Some(ttl));
        let mut written = false;
        self.cache
            .entry(key)
            .and_compute_with(|current| {
                let matches = match (current, expected) {
                    (None, None) => true,
                    (Some(current), None) => matches!(current.into_value().slot, Slot::Counter(_)),
                    (Some(current), Some(expected)) => match current.into_value().slot {
                        Slot::Value(stored) => *stored == *expected,
                        Slot::Counter(_) => false,
                    },
                    (None, Some(_)) => false,
                };
                let op = if matches {
                    written = true;
                    Op::Put(entry.clone())
                } else {
                    Op::Nop
                };
                std::future::ready(op)
            })
            .await;
        Ok(written)
    }
}
