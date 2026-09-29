use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(60);

/// 超载拒绝按次数与请求速率等比出现，逐次 warn 会让日志量随攻击流量无界增长；
/// 每个窗口只放行一条，附带上一条之后被合并的次数，逐次计数仍由 metrics 承担。
#[doc(hidden)]
pub struct WarnWindow {
    started: Instant,
    next_ms: AtomicU64,
    suppressed: AtomicU64,
}

impl Default for WarnWindow {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            next_ms: AtomicU64::new(0),
            suppressed: AtomicU64::new(0),
        }
    }
}

impl WarnWindow {
    /// 返回 `Some(suppressed)` 时调用方输出这一条日志。
    pub fn admit(&self) -> Option<u64> {
        self.admit_at(self.started.elapsed().as_millis() as u64)
    }

    fn admit_at(&self, now_ms: u64) -> Option<u64> {
        let next = self.next_ms.load(Ordering::Relaxed);
        let window = WINDOW.as_millis() as u64;
        if now_ms >= next
            && self
                .next_ms
                .compare_exchange(next, now_ms + window, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            return Some(self.suppressed.swap(0, Ordering::Relaxed));
        }
        self.suppressed.fetch_add(1, Ordering::Relaxed);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_warning_per_window_reports_how_many_were_merged() {
        let window = WarnWindow::default();
        assert_eq!(window.admit_at(0), Some(0));
        for now in [1, 30_000, 59_999] {
            assert_eq!(window.admit_at(now), None);
        }
        assert_eq!(window.admit_at(60_000), Some(3));
        assert_eq!(window.admit_at(60_001), None);
        assert_eq!(window.admit_at(500_000), Some(1));
    }

    #[test]
    fn concurrent_rejections_admit_exactly_one_warning_per_window() {
        let window = std::sync::Arc::new(WarnWindow::default());
        let admitted = std::thread::scope(|scope| {
            let handles = (0..8)
                .map(|_| {
                    scope.spawn(|| (0..10_000).filter(|_| window.admit_at(5).is_some()).count())
                })
                .collect::<Vec<_>>();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("thread"))
                .sum::<usize>()
        });
        assert_eq!(admitted, 1);
        assert_eq!(window.admit_at(60_005), Some(79_999));
    }
}
