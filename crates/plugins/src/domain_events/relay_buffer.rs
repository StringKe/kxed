use parking_lot::Mutex as SyncMutex;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// 定时冲刷已投递缓冲的最大等待间隔（远小于默认 30s 租约，降低租约被接手后的覆盖窗口）。
const SENT_FLUSH_INTERVAL: Duration = Duration::from_secs(1);

struct PendingSentState {
    lease_token: String,
    sent_at_ms: i64,
    ids: Vec<i64>,
    last_flushed_at: Instant,
    flushed_count: u64,
}

impl Default for PendingSentState {
    fn default() -> Self {
        Self {
            lease_token: String::new(),
            sent_at_ms: 0,
            ids: Vec::new(),
            last_flushed_at: Instant::now(),
            flushed_count: 0,
        }
    }
}

/// `OutboxRelay` 共享的待冲刷已发送 ID 缓冲，供轮次内批量冲刷与停机时优先落库复用。
#[derive(Default)]
pub(super) struct PendingSentBuffer {
    state: SyncMutex<PendingSentState>,
}

impl PendingSentBuffer {
    pub(super) fn reset(&self, lease_token: &str, now_ms: i64) {
        let mut state = self.state.lock();
        state.lease_token.clear();
        state.lease_token.push_str(lease_token);
        state.sent_at_ms = now_ms;
        state.ids.clear();
        state.last_flushed_at = Instant::now();
        state.flushed_count = 0;
    }

    /// 记录一条已投递成功的 ID，返回是否达到批量或时间冲刷阈值。
    pub(super) fn push(&self, lease_token: &str, id: i64, now_ms: i64, threshold: usize) -> bool {
        let mut state = self.state.lock();
        if state.lease_token != lease_token {
            state.lease_token.clear();
            state.lease_token.push_str(lease_token);
            state.sent_at_ms = now_ms;
            state.ids.clear();
            state.last_flushed_at = Instant::now();
            state.flushed_count = 0;
        }
        state.ids.push(id);
        state.ids.len() >= threshold || state.last_flushed_at.elapsed() >= SENT_FLUSH_INTERVAL
    }

    pub(super) fn snapshot(
        &self,
        lease_token: &str,
        fallback_sent_at_ms: i64,
    ) -> Option<(Vec<i64>, i64)> {
        let state = self.state.lock();
        if state.lease_token != lease_token || state.ids.is_empty() {
            return None;
        }
        let ts = if state.sent_at_ms != 0 {
            state.sent_at_ms
        } else {
            fallback_sent_at_ms
        };
        Some((state.ids.clone(), ts))
    }

    pub(super) fn confirm_flushed(&self, lease_token: &str, snapshot: Vec<i64>, updated: u64) {
        let flushed: HashSet<i64> = snapshot.into_iter().collect();
        let mut state = self.state.lock();
        if state.lease_token == lease_token {
            state.ids.retain(|id| !flushed.contains(id));
            state.last_flushed_at = Instant::now();
            state.flushed_count += updated;
        }
    }

    pub(super) fn take_flushed_count(&self, lease_token: &str) -> u64 {
        let mut state = self.state.lock();
        if state.lease_token == lease_token {
            let count = state.flushed_count;
            state.flushed_count = 0;
            count
        } else {
            0
        }
    }
}
