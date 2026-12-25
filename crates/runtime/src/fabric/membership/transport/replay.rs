//! 按发送方 (key_id, salt) 记录的 gossip 重放窗口（RFC 6479 的滑动位图）：每个发送方保留最高计数器与其下 1024 个计数器的已见位。表项只在 AEAD 通过后建立；空闲超过保留期或表满时逐出最久未见的项。

use crate::fabric::auth::{KEY_ID_LEN, SALT_LEN};
use ring::aead::LessSafeKey;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

const WINDOW_WORDS: usize = 16;
pub(crate) const WINDOW: u64 = (WINDOW_WORDS * 64) as u64;
pub(super) const MAX_SENDERS: usize = 4096;

/// 同一 salt 在两把钥下是两个发送方：轮换期间伪造的 key_id 不能借用另一把钥已缓存的 sender key。
pub(crate) type SenderId = ([u8; KEY_ID_LEN], [u8; SALT_LEN]);

struct Entry {
    key: LessSafeKey,
    top: u64,
    /// 第 i 位表示计数器 `top - i` 已见。
    seen: [u64; WINDOW_WORDS],
    last_seen: Instant,
}

impl Entry {
    fn is_replayed(&self, counter: u64) -> bool {
        if counter > self.top {
            return false;
        }
        let age = self.top - counter;
        age >= WINDOW || self.seen[(age / 64) as usize] & (1 << (age % 64)) != 0
    }

    fn mark(&mut self, counter: u64) {
        if counter > self.top {
            shift(&mut self.seen, counter - self.top);
            self.top = counter;
        }
        let age = self.top - counter;
        if age >= WINDOW {
            return;
        }
        self.seen[(age / 64) as usize] |= 1 << (age % 64);
    }
}

/// 把位图整体向「更早」方向移 `distance` 位，移出窗口的位丢弃。
fn shift(seen: &mut [u64; WINDOW_WORDS], distance: u64) {
    if distance >= WINDOW {
        *seen = [0; WINDOW_WORDS];
        return;
    }
    let words = (distance / 64) as usize;
    let bits = (distance % 64) as u32;
    for index in (0..WINDOW_WORDS).rev() {
        let low = index.checked_sub(words).map_or(0, |source| seen[source]);
        let carry = match (bits, index.checked_sub(words + 1)) {
            (0, _) | (_, None) => 0,
            (_, Some(source)) => seen[source] >> (64 - bits),
        };
        seen[index] = (low << bits) | carry;
    }
}

pub(crate) struct ReplayWindow {
    entries: HashMap<SenderId, Entry>,
    retention: Duration,
    capacity: usize,
}

impl ReplayWindow {
    pub(crate) fn new(retention: Duration) -> Self {
        Self::with_capacity(retention, MAX_SENDERS)
    }

    pub(super) fn with_capacity(retention: Duration, capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            retention,
            capacity,
        }
    }

    pub(super) fn key(&self, sender: &SenderId) -> Option<&LessSafeKey> {
        self.entries.get(sender).map(|entry| &entry.key)
    }

    pub(super) fn is_replayed(&self, sender: &SenderId, counter: u64) -> bool {
        self.entries
            .get(sender)
            .is_some_and(|entry| entry.is_replayed(counter))
    }

    /// `key` 为 `Some` 表示这是该发送方第一次通过 AEAD，需要建项。
    pub(super) fn commit(&mut self, sender: SenderId, counter: u64, key: Option<LessSafeKey>) {
        let now = Instant::now();
        if let Some(entry) = self.entries.get_mut(&sender) {
            entry.mark(counter);
            entry.last_seen = now;
            return;
        }
        let Some(key) = key else { return };
        if self.capacity == 0 {
            return;
        }
        self.evict(now);
        let mut entry = Entry {
            key,
            top: counter,
            seen: [0; WINDOW_WORDS],
            last_seen: now,
        };
        entry.mark(counter);
        self.entries.insert(sender, entry);
    }

    fn evict(&mut self, now: Instant) {
        let retention = self.retention;
        self.entries
            .retain(|_, entry| now.duration_since(entry.last_seen) < retention);
        while self.entries.len() >= self.capacity {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_seen)
                .map(|(sender, _)| *sender)
                .expect("a full replay window has entries");
            self.entries.remove(&oldest);
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::aead::{AES_256_GCM, UnboundKey};

    fn key() -> LessSafeKey {
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &[7; 32]).unwrap())
    }

    fn salt(index: usize) -> SenderId {
        let mut salt = [0u8; 16];
        salt[..8].copy_from_slice(&(index as u64).to_le_bytes());
        ([0; KEY_ID_LEN], salt)
    }

    #[test]
    fn counters_inside_the_window_are_accepted_once_in_any_order() {
        let mut window = ReplayWindow::new(Duration::from_secs(60));
        window.commit(salt(1), 100, Some(key()));
        assert!(window.is_replayed(&salt(1), 100));
        assert!(!window.is_replayed(&salt(1), 99));
        window.commit(salt(1), 99, None);
        assert!(window.is_replayed(&salt(1), 99));
        window.commit(salt(1), 100 + WINDOW - 1, None);
        assert!(!window.is_replayed(&salt(1), 101));
        assert!(window.is_replayed(&salt(1), 100));
        window.commit(salt(1), 100 + WINDOW, None);
        assert!(
            window.is_replayed(&salt(1), 100),
            "a counter that left the window is refused"
        );
        assert!(!window.is_replayed(&salt(1), 101));
        window.commit(salt(1), 100 + 10 * WINDOW, None);
        assert!(window.is_replayed(&salt(1), 100 + WINDOW));
        assert!(
            !window.is_replayed(&salt(2), 0),
            "an unknown sender is not a replay"
        );
    }

    #[test]
    fn shifting_by_a_partial_word_keeps_every_seen_bit() {
        let mut window = ReplayWindow::new(Duration::from_secs(60));
        window.commit(salt(1), 0, Some(key()));
        for counter in [5, 70, 64, 200] {
            window.commit(salt(1), counter, None);
        }
        for counter in [0, 5, 64, 70, 200] {
            assert!(window.is_replayed(&salt(1), counter), "{counter}");
        }
        for counter in [1, 63, 65, 199] {
            assert!(!window.is_replayed(&salt(1), counter), "{counter}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_least_recently_seen_sender_is_evicted_when_full_and_idle_senders_expire() {
        let mut window = ReplayWindow::with_capacity(Duration::from_secs(60), 4);
        for index in 0..4 {
            window.commit(salt(index), 0, Some(key()));
            tokio::time::advance(Duration::from_secs(1)).await;
        }
        window.commit(salt(0), 1, None);
        window.commit(salt(4), 0, Some(key()));
        assert_eq!(window.len(), 4);
        assert!(
            window.key(&salt(1)).is_none(),
            "the oldest idle sender was evicted"
        );
        assert!(window.key(&salt(0)).is_some());

        tokio::time::advance(Duration::from_secs(61)).await;
        window.commit(salt(5), 0, Some(key()));
        assert_eq!(window.len(), 1);
        assert!(window.key(&salt(5)).is_some());
    }

    #[test]
    fn the_default_window_holds_the_documented_number_of_senders() {
        let mut window = ReplayWindow::new(Duration::from_secs(60));
        for index in 0..=MAX_SENDERS {
            window.commit(salt(index), 0, Some(key()));
        }
        assert_eq!(window.len(), MAX_SENDERS);
        assert!(window.key(&salt(0)).is_none());
    }

    /// INV-04a 回归保护：即使未先调 is_replayed 直接 commit 窗口外旧序号，也不会越界 panic 且保留窗口状态。
    #[test]
    fn unchecked_stale_commit_is_ignored_without_panic() {
        for high in [WINDOW, WINDOW + 100, 1 << 32, u64::MAX] {
            let mut window = ReplayWindow::new(Duration::from_secs(60));
            window.commit(salt(1), high, Some(key()));
            for old in [0, high - WINDOW, (high - WINDOW) / 2] {
                window.commit(salt(1), old, None);
                assert!(window.is_replayed(&salt(1), high));
                assert!(window.is_replayed(&salt(1), old));
                assert!(!window.is_replayed(&salt(1), high - 1));
                assert!(!window.is_replayed(&salt(1), high - WINDOW + 1));
            }
        }
    }

    /// INV-04b 回归保护：capacity=0 在首次 commit 时安全忽略而不触发 evict panic。
    #[test]
    fn zero_capacity_window_ignores_commits_without_panic() {
        let mut window = ReplayWindow::with_capacity(Duration::from_secs(60), 0);
        for (i, seq) in [0, 1, WINDOW, u64::MAX].into_iter().enumerate() {
            window.commit(salt(i), seq, Some(key()));
            assert_eq!(window.len(), 0);
            assert!(window.key(&salt(i)).is_none());
        }
    }

    /// INV-04c 反例：容量逐出在 retention 内抹掉活跃发送方记录，使已见序号可被再次接受。
    #[test]
    fn counterexample_capacity_eviction_allows_replay_within_retention() {
        let mut window = ReplayWindow::with_capacity(Duration::from_secs(60), 2);
        window.commit(salt(1), 42, Some(key()));
        assert!(window.is_replayed(&salt(1), 42));
        window.commit(salt(2), 1, Some(key()));
        window.commit(salt(3), 1, Some(key()));
        assert!(!window.is_replayed(&salt(1), 42));
    }

    /// INV-06 有界模型检验：跨词边界与整窗偏移后，位图与精确 HashSet 参考模型在全窗口及边界外完全一致。
    #[test]
    fn bounded_model_check_sliding_window_matches_reference_set() {
        let mut window = ReplayWindow::new(Duration::from_secs(60));
        let mut seen = std::collections::HashSet::new();
        let mut top = 0u64;
        let sequence = [
            0u64, 1, 63, 64, 65, 127, 128, 191, 511, 512, 1023, 1024, 1025, 2500,
        ];
        window.commit(salt(9), 0, Some(key()));
        seen.insert(0);
        for &c in &sequence[1..] {
            if !window.is_replayed(&salt(9), c) {
                window.commit(salt(9), c, None);
                seen.insert(c);
                top = top.max(c);
            }
            for probe in top.saturating_sub(WINDOW + 8)..=top + 4 {
                let expected = seen.contains(&probe) || (top >= probe && top - probe >= WINDOW);
                assert_eq!(
                    window.is_replayed(&salt(9), probe),
                    expected,
                    "top={top} probe={probe}"
                );
            }
        }
    }
}
