use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const REPLAY_WINDOW_TTL: Duration = Duration::from_secs(125);
const REPLAY_WINDOW_CAPACITY: usize = 16_384;

type NonceKey = (String, [u8; 16]);

struct ReplayState {
    entries: HashMap<NonceKey, Instant>,
    order: VecDeque<(Instant, NonceKey)>,
}

/// 有界 Nonce 防重放窗口（125s TTL 覆盖完整 `±60s` 时钟偏差窗口、容量上限 16,384，淘汰过期条目）。
pub(crate) struct ReplayWindow {
    ttl: Duration,
    capacity: usize,
    state: Mutex<ReplayState>,
}

impl Default for ReplayWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayWindow {
    pub(crate) fn new() -> Self {
        Self::with_limits(REPLAY_WINDOW_TTL, REPLAY_WINDOW_CAPACITY)
    }

    pub(crate) fn with_limits(ttl: Duration, capacity: usize) -> Self {
        Self {
            ttl,
            capacity: capacity.max(1),
            state: Mutex::new(ReplayState {
                entries: HashMap::new(),
                order: VecDeque::new(),
            }),
        }
    }

    /// 校验 `(app_slug, nonce)` 未在防重放窗口内出现；首次出现则记录并返回 `true`，重放返回 `false`。
    pub(crate) fn accepts(&self, app_slug: &str, nonce: [u8; 16]) -> bool {
        self.accepts_at(app_slug, nonce, Instant::now())
    }

    pub(crate) fn accepts_at(&self, app_slug: &str, nonce: [u8; 16], now: Instant) -> bool {
        let mut guard = self.state.lock();
        evict_expired(&mut guard, self.ttl, now);

        let key = (app_slug.to_owned(), nonce);
        if guard.entries.contains_key(&key) {
            return false;
        }

        while guard.entries.len() >= self.capacity {
            let Some((oldest_ts, oldest_key)) = guard.order.pop_front() else {
                guard.entries.clear();
                break;
            };
            if guard.entries.get(&oldest_key) == Some(&oldest_ts) {
                guard.entries.remove(&oldest_key);
            }
        }

        guard.entries.insert(key.clone(), now);
        guard.order.push_back((now, key));
        true
    }
}

fn evict_expired(state: &mut ReplayState, ttl: Duration, now: Instant) {
    while let Some((ts, _)) = state.order.front() {
        if now.saturating_duration_since(*ts) <= ttl {
            break;
        }
        let Some((expired_ts, key)) = state.order.pop_front() else {
            break;
        };
        if state.entries.get(&key) == Some(&expired_ts) {
            state.entries.remove(&key);
        }
    }
}
