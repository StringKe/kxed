use crate::sync::atomic::{AtomicU64, Ordering};
use crate::sync::{lock, Mutex};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(60);

/// 超载拒绝按次数与请求速率等比出现，逐次 warn 会让日志量随攻击流量无界增长；
/// 每个窗口只放行一条，附带上一条之后被合并的次数，逐次计数仍由 metrics 承担。
#[doc(hidden)]
pub struct WarnWindow {
    started: Instant,
    next_ms: AtomicU64,
    suppressed: AtomicU64,
    turn: Mutex<()>,
}

impl Default for WarnWindow {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            next_ms: AtomicU64::new(0),
            suppressed: AtomicU64::new(0),
            turn: Mutex::new(()),
        }
    }
}

impl WarnWindow {
    /// 返回 `Some(suppressed)` 时调用方输出这一条日志。
    pub fn admit(&self) -> Option<u64> {
        self.admit_at(self.started.elapsed().as_millis() as u64)
    }

    fn admit_at(&self, now_ms: u64) -> Option<u64> {
        if now_ms >= self.next_ms.load(Ordering::Acquire) {
            // 先取走计数再推进窗口：推进之后的拒绝只会进入下一窗口的计数，不被本条日志吞掉。
            let _turn = lock(&self.turn);
            if now_ms >= self.next_ms.load(Ordering::Acquire) {
                let merged = self.suppressed.swap(0, Ordering::AcqRel);
                self.next_ms
                    .store(now_ms + WINDOW.as_millis() as u64, Ordering::Release);
                return Some(merged);
            }
        }
        self.suppressed.fetch_add(1, Ordering::AcqRel);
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
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::WarnWindow;
    use crate::sync::atomic::Ordering;
    use loom::sync::Arc;
    use loom::thread;

    /// 同一窗口内的并发拒绝只放行一条日志，放行的那条报出的合并数加上窗口残留计数等于拒绝总数。
    #[test]
    fn concurrent_rejections_admit_one_warning_and_account_for_the_rest() {
        loom::model(|| {
            let window = Arc::new(WarnWindow::default());
            let workers: Vec<_> = (0..3)
                .map(|_| {
                    let window = Arc::clone(&window);
                    thread::spawn(move || window.admit_at(5))
                })
                .collect();
            let admitted: Vec<Option<u64>> = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect();
            let merged: u64 = admitted.iter().flatten().sum();
            assert_eq!(admitted.iter().filter(|result| result.is_some()).count(), 1);
            assert_eq!(merged + window.suppressed.load(Ordering::Acquire), 2);
        });
    }
}
