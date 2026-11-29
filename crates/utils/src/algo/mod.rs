//! 纯算法工具：分批、键值映射确定性 Diff、HRW 一致性哈希、稳定分桶、有界 LRU 微缓存，以及 `algo-graph` 图算法。

#[cfg(feature = "algo-graph")]
#[cfg_attr(docsrs, doc(cfg(feature = "algo-graph")))]
mod graph;
mod lru;

#[cfg(feature = "algo-graph")]
#[cfg_attr(docsrs, doc(cfg(feature = "algo-graph")))]
pub use graph::{has_cycle, topological_sort, GraphError, UnionFind};
pub use lru::LruCache;

use std::collections::{BTreeMap, BTreeSet};

/// 两个有序键值映射之间的确定性差异集合。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyedDiff<K, V> {
    /// 仅出现在新映射中的键值对。
    pub inserted: BTreeMap<K, V>,
    /// 新旧映射均存在但值发生变化的键值对（值为新值）。
    pub updated: BTreeMap<K, V>,
    /// 仅出现在旧映射中的键集合。
    pub deleted: BTreeSet<K>,
}

impl<K, V> Default for KeyedDiff<K, V> {
    fn default() -> Self {
        Self {
            inserted: BTreeMap::new(),
            updated: BTreeMap::new(),
            deleted: BTreeSet::new(),
        }
    }
}

impl<K, V> KeyedDiff<K, V> {
    /// 新旧映射完全一致、无任何增删改时返回 `true`。
    pub fn is_empty(&self) -> bool {
        self.inserted.is_empty() && self.updated.is_empty() && self.deleted.is_empty()
    }

    /// 变更总条数（新增 + 更新 + 删除）。
    pub fn change_count(&self) -> usize {
        self.inserted.len() + self.updated.len() + self.deleted.len()
    }
}

/// 按单批最大条数切分切片；`max_count == 0` 时钳制为 1 以防止丢失数据。
pub fn chunk_by_count<T>(items: &[T], max_count: usize) -> Vec<&[T]> {
    if items.is_empty() {
        return Vec::new();
    }
    let size = max_count.max(1);
    items.chunks(size).collect()
}

/// 按单批最大字节数切分切片；单条自身超过 `max_bytes` 时独立成批而不丢弃。
pub fn chunk_by_bytes<T, F>(items: &[T], max_bytes: usize, mut size_of: F) -> Vec<&[T]>
where
    F: FnMut(&T) -> usize,
{
    if items.is_empty() {
        return Vec::new();
    }
    let mut batches = Vec::new();
    let mut start = 0usize;
    let mut current_bytes = 0usize;
    for (index, item) in items.iter().enumerate() {
        let item_bytes = size_of(item);
        if index > start && current_bytes.saturating_add(item_bytes) > max_bytes {
            batches.push(&items[start..index]);
            start = index;
            current_bytes = item_bytes;
        } else {
            current_bytes = current_bytes.saturating_add(item_bytes);
        }
    }
    batches.push(&items[start..]);
    batches
}

/// 比较两个 `BTreeMap` 并输出确定性顺序的 `KeyedDiff`（`inserted` / `updated` / `deleted`）。
pub fn diff_keyed_maps<K, V>(old: &BTreeMap<K, V>, new: &BTreeMap<K, V>) -> KeyedDiff<K, V>
where
    K: Ord + Clone,
    V: PartialEq + Clone,
{
    let mut diff = KeyedDiff::default();
    for (key, new_val) in new {
        match old.get(key) {
            None => {
                diff.inserted.insert(key.clone(), new_val.clone());
            }
            Some(old_val) if old_val != new_val => {
                diff.updated.insert(key.clone(), new_val.clone());
            }
            Some(_) => {}
        }
    }
    for key in old.keys() {
        if !new.contains_key(key) {
            diff.deleted.insert(key.clone());
        }
    }
    diff
}

/// 最高随机权重（HRW / Rendezvous）一致性哈希：在候选节点集合中选出唯一最高分节点。
pub fn hrw_select<'a, N: AsRef<[u8]>>(key: &[u8], nodes: &'a [N]) -> Option<&'a N> {
    nodes.iter().max_by(|left, right| {
        let left_score = hrw_score(key, left.as_ref());
        let right_score = hrw_score(key, right.as_ref());
        left_score
            .cmp(&right_score)
            .then_with(|| left.as_ref().cmp(right.as_ref()))
    })
}

/// HRW 一致性哈希排序：返回得分最高的前 `top_n` 个节点，支持多副本放置与降级备选。
pub fn hrw_rank<'a, N: AsRef<[u8]>>(key: &[u8], nodes: &'a [N], top_n: usize) -> Vec<&'a N> {
    if nodes.is_empty() || top_n == 0 {
        return Vec::new();
    }
    let mut scored: Vec<(u64, &'a N)> = nodes
        .iter()
        .map(|node| (hrw_score(key, node.as_ref()), node))
        .collect();
    scored.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| right.1.as_ref().cmp(left.1.as_ref()))
    });
    scored
        .into_iter()
        .take(top_n)
        .map(|(_, node)| node)
        .collect()
}

/// 稳定均匀分桶：将 `(seed, key)` 确定性映射到 `0..total_buckets`，`total_buckets == 0` 返回 `0`。
pub fn stable_bucket(seed: u64, key: &[u8], total_buckets: u32) -> u32 {
    if total_buckets == 0 {
        return 0;
    }
    let hash = deterministic_hash64(seed, key);
    ((u128::from(hash) * u128::from(total_buckets)) >> 64) as u32
}

/// 稳定百分比分桶：将 `(seed, key)` 确定性映射到 `0..100`（适用于灰度放量与 A/B 实验）。
pub fn stable_percentage(seed: u64, key: &[u8]) -> u8 {
    stable_bucket(seed, key, 100) as u8
}

fn hrw_score(key: &[u8], node: &[u8]) -> u64 {
    let mut state = deterministic_hash64(0x9e37_79b9_7f4a_7c15, node);
    state = splitmix64(state ^ (node.len() as u64));
    deterministic_hash64(state, key)
}

/// 跨平台确定的 64 位非密码学强雪崩混合散列，零外部依赖，适合分桶与一致性哈希。
fn deterministic_hash64(seed: u64, bytes: &[u8]) -> u64 {
    let mut state = splitmix64(seed ^ 0xa076_1d64_78bd_642f);
    let (chunks, remainder) = bytes.as_chunks::<8>();
    for chunk in chunks {
        let word = u64::from_le_bytes(*chunk);
        state = splitmix64(state ^ word);
    }
    if !remainder.is_empty() {
        let mut tail = [0u8; 8];
        tail[..remainder.len()].copy_from_slice(remainder);
        state = splitmix64(state ^ u64::from_le_bytes(tail));
    }
    splitmix64(state ^ (bytes.len() as u64).wrapping_mul(0xe703_7ed1_a0b4_28db))
}

const fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}
