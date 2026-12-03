use super::deadline::{DeadlineMap, HasDeadline};
use crate::fabric::sync::atomic::{AtomicU64, Ordering};
use crate::fabric::sync::{Mutex, MutexGuard};
use std::hash::Hash;
use std::time::Instant;

/// 槽位键是递增序号，取低位就能把相邻请求分到不同分片。
const SHARDS: usize = 16;

pub(super) fn release(occupied: &AtomicU64, count: usize) {
    if count > 0 {
        occupied.fetch_sub(count as u64, Ordering::AcqRel);
    }
}

/// 按键分片的槽位表。容量与占用由调用方给的原子计数统一记账：它同时是在途 gauge，在登记前预占、在移出后归还，所以从不超过上限，读到 0 时没有可过期的项。
pub(super) struct ShardedSlots<K, V> {
    shards: [Mutex<DeadlineMap<K, V>>; SHARDS],
    capacity: usize,
}

impl<K, V> ShardedSlots<K, V>
where
    K: Clone + Eq + Hash + Ord,
    V: HasDeadline,
{
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            shards: std::array::from_fn(|_| Mutex::new(DeadlineMap::new(capacity / SHARDS))),
            capacity,
        }
    }

    pub(super) fn shard(&self, spread: u128) -> MutexGuard<'_, DeadlineMap<K, V>> {
        self.shards[spread as usize % SHARDS].lock()
    }

    pub(super) fn try_reserve(&self, occupied: &AtomicU64) -> bool {
        let mut used = occupied.load(Ordering::Acquire);
        while used < self.capacity as u64 {
            match occupied.compare_exchange_weak(
                used,
                used + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(observed) => used = observed,
            }
        }
        false
    }

    pub(super) fn expired(&self, now: Instant) -> Vec<V> {
        self.collect(|shard| shard.expired(now))
    }

    pub(super) fn extract_if(&self, mut predicate: impl FnMut(&K, &mut V) -> bool) -> Vec<V> {
        self.collect(|shard| shard.extract_if(&mut predicate))
    }

    pub(super) fn drain(&self) -> Vec<V> {
        self.collect(DeadlineMap::drain)
    }

    fn collect(&self, mut take: impl FnMut(&mut DeadlineMap<K, V>) -> Vec<V>) -> Vec<V> {
        let mut taken = Vec::new();
        for shard in &self.shards {
            taken.append(&mut take(&mut shard.lock()));
        }
        taken
    }
}
