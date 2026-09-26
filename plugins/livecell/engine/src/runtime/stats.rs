use super::LivecellRuntime;
use std::sync::atomic::Ordering;

/// 进程内 Livecell 容量的只读快照，宿主据此导出 gauge 与 counter。每 page 的 processed 环
/// 在 page 锁内，逐页等锁会阻塞采集，所以只给全局回放环的字节。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LivecellStats {
    pub pages: usize,
    pub sessions: usize,
    pub retired_replay_bytes: usize,
    pub remount_replay_bytes: usize,
    /// `max_pages` 满载时被拒绝的 mount 累计次数。
    pub capacity_rejected: u64,
}

impl LivecellRuntime {
    pub fn stats(&self) -> LivecellStats {
        LivecellStats {
            pages: self.inner.pages.lock().expect("Livecell pages").len(),
            sessions: self.inner.sessions.lock().expect("Livecell sessions").len(),
            retired_replay_bytes: self.inner.retired.lock().expect("Livecell retired").bytes(),
            remount_replay_bytes: self
                .inner
                .remounts
                .lock()
                .expect("Livecell remounts")
                .bytes(),
            capacity_rejected: self.inner.capacity_rejected.load(Ordering::Relaxed),
        }
    }
}
