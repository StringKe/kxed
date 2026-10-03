use super::PresenceRuntime;
use kxed_fabric::NodeId;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::Ordering;
use std::time::Duration;

const FIRST_RETRY: Duration = Duration::from_millis(2);

/// Busy 重试从 2ms 起每次翻倍，实际等待落在该档的 50% 到 100% 之间且不越过剩余期限，
/// 同一批被拒的发送因此不会以固定节奏同刻重撞。
pub(crate) struct FrameRetry {
    entropy: u64,
    attempt: u32,
}

impl FrameRetry {
    pub(crate) fn new(peer: NodeId) -> Self {
        Self {
            entropy: RandomState::new().hash_one(peer),
            attempt: 0,
        }
    }

    pub(crate) fn next_delay(&mut self, remaining: Duration) -> Duration {
        let base = FIRST_RETRY.saturating_mul(1 << self.attempt.min(16));
        self.attempt = self.attempt.saturating_add(1);
        let nanos = u64::try_from(base.as_nanos()).unwrap_or(u64::MAX);
        let half = nanos / 2;
        let mix = self.entropy.rotate_left(self.attempt % 64) ^ u64::from(self.attempt);
        Duration::from_nanos(nanos - half + mix % (half + 1)).min(remaining)
    }
}

impl PresenceRuntime {
    pub(super) async fn retry_delay(&self, delay: Duration) -> bool {
        let mut closing = std::pin::pin!(self.close_notify.notified());
        closing.as_mut().enable();
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        tokio::select! {
            _ = tokio::time::sleep(delay) => true,
            _ = closing => false,
        }
    }
}
