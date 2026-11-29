//! 有界容量 O(1) LRU 微缓存（零 `unsafe`，索引双向链表 + 哈希索引实现）。

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug)]
struct Slot<K, V> {
    key: K,
    value: V,
    prev: Option<usize>,
    next: Option<usize>,
}

/// 固定容量上限的 LRU 内存缓存；容量为 0 时拒绝缓存任何条目。
#[derive(Debug)]
pub struct LruCache<K, V> {
    capacity: usize,
    index: HashMap<K, usize>,
    slots: Vec<Option<Slot<K, V>>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
}

impl<K, V> LruCache<K, V>
where
    K: Eq + Hash + Clone,
{
    /// 创建容量上限为 `capacity` 的有界 LRU 缓存。
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            index: HashMap::with_capacity(capacity.min(64)),
            slots: Vec::with_capacity(capacity.min(64)),
            free: Vec::new(),
            head: None,
            tail: None,
        }
    }

    /// 缓存容量上限。
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// 当前缓存条目数。
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// 缓存是否为空。
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// 判断键是否存在（不更新最近访问顺序）。
    pub fn contains<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.index.contains_key(key)
    }

    /// 读取键对应的值引用（不更新最近访问顺序）。
    pub fn peek<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let &slot_idx = self.index.get(key)?;
        self.slots[slot_idx].as_ref().map(|slot| &slot.value)
    }

    /// 读取键对应的值引用并将其提升为最近访问。
    pub fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let &slot_idx = self.index.get(key)?;
        self.move_to_front(slot_idx);
        self.slots[slot_idx].as_ref().map(|slot| &slot.value)
    }

    /// 读取键对应的值可变引用并将其提升为最近访问。
    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let &slot_idx = self.index.get(key)?;
        self.move_to_front(slot_idx);
        self.slots[slot_idx].as_mut().map(|slot| &mut slot.value)
    }

    /// 写入键值对；若键已存在返回旧值并刷新访问序，超容量时淘汰最久未用项。
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        if self.capacity == 0 {
            return None;
        }
        if let Some(&slot_idx) = self.index.get(&key) {
            self.move_to_front(slot_idx);
            let slot = self.slots[slot_idx].as_mut()?;
            return Some(std::mem::replace(&mut slot.value, value));
        }
        if self.index.len() >= self.capacity {
            self.evict_tail();
        }
        let slot_idx = self.alloc_slot(Slot {
            key: key.clone(),
            value,
            prev: None,
            next: None,
        });
        self.push_front(slot_idx);
        self.index.insert(key, slot_idx);
        None
    }

    /// 按键移除条目并返回其值。
    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let slot_idx = self.index.remove(key)?;
        self.detach(slot_idx);
        let slot = self.slots[slot_idx].take()?;
        self.free.push(slot_idx);
        Some(slot.value)
    }

    /// 清空全部条目但保留容量配置。
    pub fn clear(&mut self) {
        self.index.clear();
        self.slots.clear();
        self.free.clear();
        self.head = None;
        self.tail = None;
    }

    fn alloc_slot(&mut self, slot: Slot<K, V>) -> usize {
        if let Some(idx) = self.free.pop() {
            self.slots[idx] = Some(slot);
            idx
        } else {
            let idx = self.slots.len();
            self.slots.push(Some(slot));
            idx
        }
    }

    fn move_to_front(&mut self, slot_idx: usize) {
        if self.head == Some(slot_idx) {
            return;
        }
        self.detach(slot_idx);
        self.push_front(slot_idx);
    }

    fn push_front(&mut self, slot_idx: usize) {
        let old_head = self.head;
        if let Some(slot) = self.slots[slot_idx].as_mut() {
            slot.prev = None;
            slot.next = old_head;
        }
        if let Some(head_idx) = old_head {
            if let Some(head_slot) = self.slots[head_idx].as_mut() {
                head_slot.prev = Some(slot_idx);
            }
        } else {
            self.tail = Some(slot_idx);
        }
        self.head = Some(slot_idx);
    }

    fn detach(&mut self, slot_idx: usize) {
        let (prev, next) = match self.slots[slot_idx].as_ref() {
            Some(slot) => (slot.prev, slot.next),
            None => return,
        };
        if let Some(prev_idx) = prev {
            if let Some(prev_slot) = self.slots[prev_idx].as_mut() {
                prev_slot.next = next;
            }
        } else {
            self.head = next;
        }
        if let Some(next_idx) = next {
            if let Some(next_slot) = self.slots[next_idx].as_mut() {
                next_slot.prev = prev;
            }
        } else {
            self.tail = prev;
        }
        if let Some(slot) = self.slots[slot_idx].as_mut() {
            slot.prev = None;
            slot.next = None;
        }
    }

    fn evict_tail(&mut self) {
        let Some(tail_idx) = self.tail else {
            return;
        };
        self.detach(tail_idx);
        if let Some(slot) = self.slots[tail_idx].take() {
            self.index.remove(&slot.key);
            self.free.push(tail_idx);
        }
    }
}
