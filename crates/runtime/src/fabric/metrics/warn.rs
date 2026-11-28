use super::Metrics;
use crate::fabric::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// 同一类 warn 每 30 秒至多一条，其余降为 debug 并计入下一条的 `suppressed`。
pub(crate) const WARN_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(crate) struct WarnWindow {
    warned_at: Option<Instant>,
    suppressed: u64,
}

impl WarnWindow {
    /// `Some(suppressed)` 表示这一条写 warn，并带上自上一条以来被降级的条数。
    pub(crate) fn permit(&mut self, now: Instant, force: bool) -> Option<u64> {
        let quiet = self
            .warned_at
            .is_some_and(|at| now.saturating_duration_since(at) < WARN_INTERVAL);
        if quiet && !force {
            self.suppressed += 1;
            return None;
        }
        self.warned_at = Some(now);
        Some(std::mem::take(&mut self.suppressed))
    }
}

impl Metrics {
    /// 每次丢弃都计数；warn 全进程共用一个窗口，返回值含义同 [`WarnWindow::permit`]。
    pub(crate) fn record_foreign_settle(&self, now: Instant) -> Option<u64> {
        self.foreign_settle.fetch_add(1, Ordering::Relaxed);
        self.foreign_settle_warnings.lock().permit(now, false)
    }
}
