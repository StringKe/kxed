//! 零开销切片、集合变换与 JSON 路径/深度合并助手。

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// 按键函数对序列分组，组内保持原相对顺序。
pub fn group_by<T, K, F>(items: impl IntoIterator<Item = T>, mut key_fn: F) -> HashMap<K, Vec<T>>
where
    K: Eq + Hash,
    F: FnMut(&T) -> K,
{
    let mut groups: HashMap<K, Vec<T>> = HashMap::new();
    for item in items {
        let key = key_fn(&item);
        groups.entry(key).or_default().push(item);
    }
    groups
}

/// 按键函数构建索引映射（若键重复，后出现项覆盖先前项）。
pub fn key_by<T, K, F>(items: impl IntoIterator<Item = T>, mut key_fn: F) -> HashMap<K, T>
where
    K: Eq + Hash,
    F: FnMut(&T) -> K,
{
    let iter = items.into_iter();
    let mut map = HashMap::with_capacity(iter.size_hint().0);
    for item in iter {
        let key = key_fn(&item);
        map.insert(key, item);
    }
    map
}

/// 按键函数去重，严格保留每个键首次出现的元素与原始顺序。
pub fn unique_by<T, K, F>(items: impl IntoIterator<Item = T>, mut key_fn: F) -> Vec<T>
where
    K: Eq + Hash,
    F: FnMut(&T) -> K,
{
    let iter = items.into_iter();
    let mut seen = HashSet::with_capacity(iter.size_hint().0);
    let mut output = Vec::with_capacity(iter.size_hint().0);
    for item in iter {
        if seen.insert(key_fn(&item)) {
            output.push(item);
        }
    }
    output
}

/// 从集合中投影提取字段列表。
pub fn pluck<T, U, F>(items: impl IntoIterator<Item = T>, map_fn: F) -> Vec<U>
where
    F: FnMut(T) -> U,
{
    items.into_iter().map(map_fn).collect()
}

/// 将集合按 `Ok(L)` / `Err(R)` 单趟分区为左右两个 `Vec`，支持两侧同时变换类型。
pub fn partition_map<T, L, R, F>(
    items: impl IntoIterator<Item = T>,
    mut split_fn: F,
) -> (Vec<L>, Vec<R>)
where
    F: FnMut(T) -> Result<L, R>,
{
    let mut left = Vec::new();
    let mut right = Vec::new();
    for item in items {
        match split_fn(item) {
            Ok(l) => left.push(l),
            Err(r) => right.push(r),
        }
    }
    (left, right)
}

/// 将 `Vec<T>` 按固定块大小切分为 `Vec<Vec<T>>`；`chunk_size == 0` 等价于 `1`（绝不 panic 且展平恒等于原序列）。
pub fn chunk_vec<T>(items: Vec<T>, chunk_size: usize) -> Vec<Vec<T>> {
    if items.is_empty() {
        return Vec::new();
    }
    let size = chunk_size.max(1);
    let mut chunks = Vec::with_capacity(items.len().div_ceil(size));
    let mut iter = items.into_iter();
    loop {
        let mut chunk = Vec::with_capacity(size);
        for _ in 0..size {
            match iter.next() {
                Some(item) => chunk.push(item),
                None => break,
            }
        }
        if chunk.is_empty() {
            break;
        }
        chunks.push(chunk);
    }
    chunks
}

/// 按点分路径读取 JSON 嵌套值（如 `"user.profile.name"` 或数组下标 `"items.0.id"`）。
pub fn json_get_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(value);
    }
    let mut current = value;
    for segment in path.split('.') {
        if segment.is_empty() {
            return None;
        }
        current = match current {
            Value::Object(map) => map.get(segment)?,
            Value::Array(items) => {
                let index = segment.parse::<usize>().ok()?;
                items.get(index)?
            }
            _ => return None,
        };
    }
    Some(current)
}

/// 递归深度合并 JSON 对象：双侧均为对象时逐键递归合并，其余情况直接以 `patch` 覆盖 `target`。
pub fn json_deep_merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(target_map), Value::Object(patch_map)) => {
            for (key, value) in patch_map {
                match target_map.get_mut(key) {
                    Some(existing) => json_deep_merge(existing, value),
                    None => {
                        target_map.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (target, patch) => *target = patch.clone(),
    }
}
