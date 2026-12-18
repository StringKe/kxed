//! 基于依赖版本号（Epoch）与多租户权限隔离键的组件级缓存。

use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

/// 单调递增依赖版本号（支持多线程原子读取与递增）。
#[derive(Debug, Default)]
pub struct DepEpoch {
    inner: AtomicU64,
}

impl DepEpoch {
    pub const fn new(initial: u64) -> Self {
        Self {
            inner: AtomicU64::new(initial),
        }
    }

    #[inline]
    pub fn load(&self) -> u64 {
        self.inner.load(Ordering::Acquire)
    }

    #[inline]
    pub fn bump(&self) -> u64 {
        self.inner.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[inline]
    pub fn reset(&self, version: u64) {
        self.inner.store(version, Ordering::Release);
    }
}

static NEXT_DEP_STORE_ID: AtomicU64 = AtomicU64::new(1);

/// 依赖版本仓库（全局/应用级共享），含 `global_version` 快路径与独立内部失效代次。
pub struct DepStore {
    store_id: u64,
    global_version: AtomicU64,
    invalidation_gen: AtomicU64,
    writers: AtomicU64,
    epochs: Vec<DepEpoch>,
}

struct PendingWrite<'a>(&'a AtomicU64);

impl Drop for PendingWrite<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl DepStore {
    pub fn new(num_deps: usize) -> Self {
        let mut epochs = Vec::with_capacity(num_deps);
        for _ in 0..num_deps {
            epochs.push(DepEpoch::new(1));
        }
        Self {
            store_id: NEXT_DEP_STORE_ID.fetch_add(1, Ordering::Relaxed),
            global_version: AtomicU64::new(1),
            invalidation_gen: AtomicU64::new(1),
            writers: AtomicU64::new(0),
            epochs,
        }
    }

    #[inline]
    pub fn store_id(&self) -> u64 {
        self.store_id
    }

    #[inline]
    pub fn global_version(&self) -> u64 {
        self.global_version.load(Ordering::Acquire)
    }

    #[inline]
    fn reset_epoch(&self) -> u64 {
        self.invalidation_gen.load(Ordering::Acquire)
    }

    #[inline]
    pub fn epoch(&self, dep_id: u32) -> u64 {
        self.epochs
            .get(dep_id as usize)
            .map(DepEpoch::load)
            .unwrap_or(0)
    }

    #[inline]
    fn begin_write(&self) -> PendingWrite<'_> {
        self.writers.fetch_add(1, Ordering::AcqRel);
        PendingWrite(&self.writers)
    }

    #[inline]
    pub fn bump(&self, dep_id: u32) -> u64 {
        let epoch = &self.epochs[dep_id as usize];
        let _write = self.begin_write();
        self.global_version.fetch_add(1, Ordering::AcqRel);
        let next = epoch.bump();
        self.global_version.fetch_add(1, Ordering::Release);
        next
    }

    #[inline]
    pub fn reset_all(&self, version: u64) {
        let _write = self.begin_write();
        self.invalidation_gen.fetch_add(1, Ordering::AcqRel);
        for ep in &self.epochs {
            ep.reset(version);
        }
        self.global_version.store(version, Ordering::Release);
        self.invalidation_gen.fetch_add(1, Ordering::Release);
    }
}

/// 渲染期依赖自动采集器（栈上 `SmallVec` 存储前 4 个依赖，零堆分配）。
pub struct DepTracker<'a> {
    store: &'a DepStore,
    recorded: SmallVec<[(u32, u64); 4]>,
}

impl<'a> DepTracker<'a> {
    #[inline]
    pub fn new(store: &'a DepStore) -> Self {
        Self {
            store,
            recorded: SmallVec::new(),
        }
    }

    #[inline]
    pub fn track(&mut self, dep_id: u32) -> u64 {
        let ep = self.store.epoch(dep_id);
        if !self.recorded.iter().any(|&(id, _)| id == dep_id) {
            self.recorded.push((dep_id, ep));
        }
        ep
    }

    #[inline]
    pub fn finish(self) -> SmallVec<[(u32, u64); 4]> {
        self.recorded
    }
}

/// 强隔离缓存键：包含组件标识、多租户 `tenant_id` 与权限版本 `auth_epoch`，严防跨租户/越权缓存污染。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CacheKey {
    pub component_id: u64,
    pub tenant_id: u64,
    pub auth_epoch: u64,
}

impl CacheKey {
    pub const fn new(component_id: u64, tenant_id: u64, auth_epoch: u64) -> Self {
        Self {
            component_id,
            tenant_id,
            auth_epoch,
        }
    }
}

struct CacheEntry<P, V> {
    store_id: u64,
    props: P,
    seen_gen: u64,
    seen_global: u64,
    deps: SmallVec<[(u32, u64); 4]>,
    value: V,
}

/// 组件级渲染缓存：强类型 `P: PartialEq` 校验、`global_version` 快路径与 `deps` 自动失效。
pub struct ComponentCache<P, V> {
    entries: HashMap<CacheKey, CacheEntry<P, V>>,
    max_entries: usize,
    hits: u64,
    misses: u64,
}

impl<P, V> Default for ComponentCache<P, V> {
    fn default() -> Self {
        Self::with_capacity(64, 1_024)
    }
}

impl<P, V> ComponentCache<P, V> {
    pub fn with_capacity(initial_cap: usize, max_entries: usize) -> Self {
        Self {
            entries: HashMap::with_capacity(initial_cap),
            max_entries: max_entries.max(1),
            hits: 0,
            misses: 0,
        }
    }

    #[inline]
    pub fn hits(&self) -> u64 {
        self.hits
    }

    #[inline]
    pub fn misses(&self) -> u64 {
        self.misses
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn invalidate_tenant(&mut self, tenant_id: u64) {
        self.entries.retain(|k, _| k.tenant_id != tenant_id);
    }

    pub fn get_or_render<F>(&mut self, key: CacheKey, props: P, store: &DepStore, render: F) -> &V
    where
        P: PartialEq,
        F: FnOnce(&mut DepTracker<'_>) -> V,
    {
        let store_id = store.store_id();
        // 先观察在途写者，再读版本。并发写者可能让全局版本暂时不变，此时逐项核对依赖。
        let quiescent = store.writers.load(Ordering::Acquire) == 0;
        let current_gen = store.reset_epoch();
        let current_global = store.global_version();
        let hit = self.entries.get(&key).is_some_and(|entry| {
            if entry.store_id != store_id || entry.props != props || entry.seen_gen != current_gen {
                return false;
            }
            if quiescent && entry.seen_global == current_global {
                return true;
            }
            entry
                .deps
                .iter()
                .all(|&(dep_id, seen_ep)| store.epoch(dep_id) == seen_ep)
        });

        if hit {
            self.hits += 1;
            let entry = self.entries.get_mut(&key).unwrap();
            entry.seen_global = current_global;
            return &entry.value;
        }

        self.misses += 1;
        if self.entries.len() >= self.max_entries && !self.entries.contains_key(&key) {
            self.entries.clear();
        }
        let mut tracker = DepTracker::new(store);
        let value = render(&mut tracker);
        let deps = tracker.finish();
        self.entries.insert(
            key.clone(),
            CacheEntry {
                store_id,
                props,
                seen_gen: current_gen,
                seen_global: current_global,
                deps,
                value,
            },
        );
        &self.entries.get(&key).unwrap().value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn resetting_after_overlapping_bumps_observes_each_published_epoch(
            updates in prop::collection::vec(0u32..8, 1..17),
            version in 0u64..10,
        ) {
            let store = DepStore::new(8);
            let mut cache = ComponentCache::default();
            let mut read = || *cache.get_or_render(CacheKey::new(1, 1, 1), (), &store, |tracker| {
                std::array::from_fn::<_, 8, _>(|id| tracker.track(id as u32))
            });
            let mut expected = [1; 8];
            prop_assert_eq!(read(), expected);
            let reset = store.begin_write();
            store.invalidation_gen.fetch_add(1, Ordering::AcqRel);
            for (index, epoch) in store.epochs.iter().enumerate() {
                for &id in updates.iter().skip(index).step_by(8) {
                    store.bump(id);
                    expected[id as usize] += 1;
                }
                prop_assert_eq!(read(), expected);
                epoch.reset(version);
                expected[index] = version;
                prop_assert_eq!(read(), expected);
            }
            store.global_version.store(version, Ordering::Release);
            store.invalidation_gen.fetch_add(1, Ordering::Release);
            drop(reset);
            prop_assert_eq!(read(), expected);
        }
    }

    #[test]
    fn two_inflight_writers_must_not_hide_an_observed_epoch() {
        let store = DepStore::new(2);
        let mut cache = ComponentCache::<(), u64>::default();
        let mut read = || *cache.get_or_render(CacheKey::new(1, 1, 1), (), &store, |t| t.track(0));
        assert_eq!(read(), 1);
        let _first = store.begin_write();
        store.global_version.fetch_add(1, Ordering::AcqRel);
        let _second = store.begin_write();
        store.global_version.fetch_add(1, Ordering::AcqRel);
        assert_eq!(read(), 1);
        store.epochs[0].bump();
        assert_eq!(read(), store.epoch(0));
    }

    #[test]
    fn reset_in_progress_checks_epochs_before_the_final_generation_is_published() {
        let store = DepStore::new(2);
        let mut cache = ComponentCache::<(), u64>::default();
        let mut read = || *cache.get_or_render(CacheKey::new(1, 1, 1), (), &store, |t| t.track(1));
        let _write = store.begin_write();
        store.invalidation_gen.fetch_add(1, Ordering::AcqRel);
        assert_eq!(read(), 1);
        store.epochs[1].reset(9);
        assert_eq!(read(), 9);
    }
}
