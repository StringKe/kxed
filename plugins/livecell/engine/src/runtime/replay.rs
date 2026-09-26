use std::collections::VecDeque;

/// 回放环同时按条数与序列化字节限额：每条都存完整响应，只限条数时上界是条数乘以响应上限。
/// 最新一条无论多大都保留，浏览器超时重放的正是刚完成的那条命令。
pub(super) struct ReplayRing<T> {
    entries: VecDeque<(usize, T)>,
    bytes: usize,
}

impl<T> Default for ReplayRing<T> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
        }
    }
}

impl<T> ReplayRing<T> {
    pub(super) fn push(&mut self, entry: T, bytes: usize, max_entries: usize, max_bytes: usize) {
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.push_back((bytes, entry));
        while self.entries.len() > 1 && (self.entries.len() > max_entries || self.bytes > max_bytes)
        {
            self.pop_front();
        }
    }

    /// 条目按完成顺序追加，过期只可能发生在队首。
    pub(super) fn expire_while(&mut self, expired: impl Fn(&T) -> bool) {
        while self
            .entries
            .front()
            .is_some_and(|(_, entry)| expired(entry))
        {
            self.pop_front();
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &T> {
        self.entries.iter().map(|(_, entry)| entry)
    }

    /// 按完成顺序交出全部条目与各自的计费字节。
    pub(super) fn drain(&mut self) -> impl Iterator<Item = (usize, T)> + '_ {
        self.bytes = 0;
        self.entries.drain(..)
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    fn pop_front(&mut self) {
        if let Some((bytes, _)) = self.entries.pop_front() {
            self.bytes = self.bytes.saturating_sub(bytes);
        }
    }
}
