use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const REPLAY_WINDOW_TTL: Duration = Duration::from_secs(125);
const REPLAY_PER_PEER_CAPACITY: usize = 2_048;
const REPLAY_TOTAL_CAPACITY: usize = 16_384;

#[derive(Default)]
struct PeerBucket {
    entries: HashMap<[u8; 16], Instant>,
    order: VecDeque<(Instant, [u8; 16])>,
}

impl PeerBucket {
    fn evict_expired(&mut self, ttl: Duration, now: Instant) -> usize {
        let mut removed = 0;
        while let Some((ts, _)) = self.order.front() {
            if now.saturating_duration_since(*ts) <= ttl {
                break;
            }
            let Some((expired_ts, nonce)) = self.order.pop_front() else {
                break;
            };
            if self.entries.get(&nonce) == Some(&expired_ts) {
                self.entries.remove(&nonce);
                removed += 1;
            }
        }
        removed
    }

    fn evict_oldest(&mut self) -> bool {
        while let Some((oldest_ts, oldest_nonce)) = self.order.pop_front() {
            if self.entries.get(&oldest_nonce) == Some(&oldest_ts) {
                self.entries.remove(&oldest_nonce);
                return true;
            }
        }
        let had = !self.entries.is_empty();
        self.entries.clear();
        had
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

struct ReplayState {
    buckets: HashMap<String, PeerBucket>,
    total_entries: usize,
}

/// 按 `app_slug` 分桶的有界 Nonce 防重放窗口：
/// 125s TTL 覆盖完整 `±60s` 时钟偏差窗，每 peer 独立上限 2,048、全局总上限 16,384，
/// 同 peer 桶内按 FIFO 淘汰，防止单个 peer 洪泛挤出其他 peer 尚未过期的 nonce。
pub(crate) struct ReplayWindow {
    ttl: Duration,
    per_peer_capacity: usize,
    total_capacity: usize,
    state: Mutex<ReplayState>,
}

impl Default for ReplayWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayWindow {
    pub(crate) fn new() -> Self {
        Self::with_bucket_limits(
            REPLAY_WINDOW_TTL,
            REPLAY_PER_PEER_CAPACITY,
            REPLAY_TOTAL_CAPACITY,
        )
    }

    #[cfg(test)]
    pub(crate) fn with_limits(ttl: Duration, capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self::with_bucket_limits(ttl, cap, cap)
    }

    pub(crate) fn with_bucket_limits(
        ttl: Duration,
        per_peer_capacity: usize,
        total_capacity: usize,
    ) -> Self {
        let total_cap = total_capacity.max(1);
        let peer_cap = per_peer_capacity.max(1).min(total_cap);
        Self {
            ttl,
            per_peer_capacity: peer_cap,
            total_capacity: total_cap,
            state: Mutex::new(ReplayState {
                buckets: HashMap::new(),
                total_entries: 0,
            }),
        }
    }

    /// 校验 `(app_slug, nonce)` 未在防重放窗口内出现；首次出现则记录并返回 `true`，重放返回 `false`。
    pub(crate) fn accepts(&self, app_slug: &str, nonce: [u8; 16]) -> bool {
        self.accepts_at(app_slug, nonce, Instant::now())
    }

    pub(crate) fn accepts_at(&self, app_slug: &str, nonce: [u8; 16], now: Instant) -> bool {
        let mut guard = self.state.lock();
        let state = &mut *guard;

        if let Some(bucket) = state.buckets.get_mut(app_slug) {
            let removed = bucket.evict_expired(self.ttl, now);
            state.total_entries = state.total_entries.saturating_sub(removed);
            if bucket.entries.contains_key(&nonce) {
                return false;
            }
        }

        if state.total_entries >= self.total_capacity {
            evict_expired_all(state, self.ttl, now);
        }

        let bucket_len = state
            .buckets
            .get(app_slug)
            .map_or(0, |bucket| bucket.entries.len());

        if bucket_len < self.per_peer_capacity && state.total_entries >= self.total_capacity {
            if let Some(bucket) = state.buckets.get_mut(app_slug) {
                if bucket.evict_oldest() {
                    state.total_entries = state.total_entries.saturating_sub(1);
                } else {
                    return false;
                }
            } else {
                // 全局窗口已被其他 peer 未过期条目占满时 fail-closed，绝不驱逐其他 peer 的未过期 nonce。
                return false;
            }
        }

        let bucket = state.buckets.entry(app_slug.to_owned()).or_default();
        while bucket.entries.len() >= self.per_peer_capacity {
            if bucket.evict_oldest() {
                state.total_entries = state.total_entries.saturating_sub(1);
            } else {
                break;
            }
        }

        bucket.entries.insert(nonce, now);
        bucket.order.push_back((now, nonce));
        state.total_entries += 1;
        true
    }
}

fn evict_expired_all(state: &mut ReplayState, ttl: Duration, now: Instant) {
    let mut removed_total = 0;
    state.buckets.retain(|_, bucket| {
        removed_total += bucket.evict_expired(ttl, now);
        !bucket.is_empty()
    });
    state.total_entries = state.total_entries.saturating_sub(removed_total);
}
