use std::borrow::Borrow;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

/// 全局回放环的键：page token 与 event_id。
pub(super) type PageEvent = (String, String);

/// 回放环同时按条数与序列化字节限额：每条都存完整响应，只限条数时上界是条数乘以响应上限。
/// 最新一条无论多大都保留，浏览器超时重放的正是刚完成的那条命令。
/// 每条命令都要在全局锁内查一次回放环，所以按键建索引，VecDeque 只负责淘汰顺序。
pub(super) struct ReplayRing<K, T> {
    entries: VecDeque<Slot<K, T>>,
    index: HashMap<K, u64>,
    next: u64,
    bytes: usize,
}

struct Slot<K, T> {
    seq: u64,
    bytes: usize,
    key: K,
    entry: T,
}

impl<K, T> Default for ReplayRing<K, T> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            index: HashMap::new(),
            next: 0,
            bytes: 0,
        }
    }
}

impl<K: Hash + Eq + Clone, T> ReplayRing<K, T> {
    pub(super) fn push(
        &mut self,
        key: K,
        entry: T,
        bytes: usize,
        max_entries: usize,
        max_bytes: usize,
    ) {
        let seq = self.next;
        self.next += 1;
        self.bytes = self.bytes.saturating_add(bytes);
        self.index.insert(key.clone(), seq);
        self.entries.push_back(Slot {
            seq,
            bytes,
            key,
            entry,
        });
        while self.entries.len() > 1 && (self.entries.len() > max_entries || self.bytes > max_bytes)
        {
            self.pop_front();
        }
    }

    /// 同键多次写入时返回最新一条。
    pub(super) fn get<Q>(&self, key: &Q) -> Option<&T>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let seq = *self.index.get(key)?;
        let front = self.entries.front()?.seq;
        let offset = usize::try_from(seq.checked_sub(front)?).ok()?;
        self.entries.get(offset).map(|slot| &slot.entry)
    }

    /// 条目按完成顺序追加，过期只可能发生在队首。
    pub(super) fn expire_while(&mut self, expired: impl Fn(&T) -> bool) {
        while self
            .entries
            .front()
            .is_some_and(|slot| expired(&slot.entry))
        {
            self.pop_front();
        }
    }

    #[cfg(test)]
    pub(super) fn iter(&self) -> impl Iterator<Item = &T> {
        self.entries.iter().map(|slot| &slot.entry)
    }

    /// 交出最新一条及其计费字节并清空其余条目。
    pub(super) fn take_latest(&mut self) -> Option<(K, usize, T)> {
        let slot = self.entries.pop_back()?;
        self.entries.clear();
        self.index.clear();
        self.bytes = 0;
        Some((slot.key, slot.bytes, slot.entry))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    fn pop_front(&mut self) {
        if let Some(slot) = self.entries.pop_front() {
            self.bytes = self.bytes.saturating_sub(slot.bytes);
            if self.index.get(&slot.key) == Some(&slot.seq) {
                self.index.remove(&slot.key);
            }
        }
    }
}
