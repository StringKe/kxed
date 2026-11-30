//! 按键哈希分片的并发有界 LRU 缓存，降低高并发设备识别热路径的锁争用，同时保持总容量上界不变。

use kxed_utils::algo::LruCache;
use parking_lot::Mutex;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash};

const CACHE_SHARDS: usize = 16;
/// 容量低于分片数两倍时退化为单分片，避免极小容量下因哈希撞片导致过早淘汰。
const MIN_SHARDED_CAPACITY: usize = CACHE_SHARDS * 2;

pub(crate) struct ShardedLru<K, V> {
    capacity: usize,
    shards: Box<[Mutex<LruCache<K, V>>]>,
    hasher: RandomState,
}

impl<K, V> ShardedLru<K, V>
where
    K: Eq + Hash + Clone,
{
    pub(crate) fn new(capacity: usize) -> Self {
        let shards = if capacity == 0 {
            Vec::new()
        } else if capacity < MIN_SHARDED_CAPACITY {
            vec![Mutex::new(LruCache::new(capacity))]
        } else {
            let base = capacity / CACHE_SHARDS;
            let remainder = capacity % CACHE_SHARDS;
            (0..CACHE_SHARDS)
                .map(|index| Mutex::new(LruCache::new(base + usize::from(index < remainder))))
                .collect()
        };
        Self {
            capacity,
            shards: shards.into_boxed_slice(),
            hasher: RandomState::new(),
        }
    }

    pub(crate) fn capacity(&self) -> usize {
        self.capacity
    }

    pub(crate) fn len(&self) -> usize {
        self.shards.iter().map(|shard| shard.lock().len()).sum()
    }

    pub(crate) fn clear(&self) {
        for shard in &self.shards {
            shard.lock().clear();
        }
    }

    pub(crate) fn get(&self, key: &K) -> Option<V>
    where
        V: Clone,
    {
        let shard = self.shard_for(key)?;
        shard.lock().get(key).cloned()
    }

    pub(crate) fn insert(&self, key: K, value: V) {
        if let Some(shard) = self.shard_for(&key) {
            shard.lock().insert(key, value);
        }
    }

    fn shard_for(&self, key: &K) -> Option<&Mutex<LruCache<K, V>>> {
        match self.shards.len() {
            0 => None,
            1 => Some(&self.shards[0]),
            count => {
                let hash = self.hasher.hash_one(key);
                Some(&self.shards[(hash as usize) % count])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_capacity_disables_storage_without_allocating_shards() {
        let cache: ShardedLru<String, usize> = ShardedLru::new(0);
        assert_eq!(cache.capacity(), 0);
        assert!(cache.shards.is_empty());
        cache.insert("k".to_owned(), 1);
        assert_eq!(cache.get(&"k".to_owned()), None);
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn small_capacity_uses_single_shard_with_exact_lru_bound() {
        let cache: ShardedLru<usize, usize> = ShardedLru::new(2);
        assert_eq!(cache.capacity(), 2);
        assert_eq!(cache.shards.len(), 1);
        cache.insert(1, 10);
        cache.insert(2, 20);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(&1), Some(10));
        cache.insert(3, 30);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(&1), Some(10));
        assert_eq!(cache.get(&2), None);
        assert_eq!(cache.get(&3), Some(30));
    }

    #[test]
    fn sharded_capacity_sums_to_total_and_never_exceeds_bound() {
        let capacity = 100;
        let cache: ShardedLru<usize, usize> = ShardedLru::new(capacity);
        assert_eq!(cache.capacity(), capacity);
        assert_eq!(cache.shards.len(), CACHE_SHARDS);
        let shard_cap_sum: usize = cache.shards.iter().map(|s| s.lock().capacity()).sum();
        assert_eq!(shard_cap_sum, capacity);

        for key in 0..500 {
            cache.insert(key, key * 2);
        }
        assert!(cache.len() <= capacity);
        assert_ne!(cache.len(), 0);
        cache.clear();
        assert_eq!(cache.len(), 0);
    }
}
