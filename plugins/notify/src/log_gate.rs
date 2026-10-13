use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(10);

/// 库或投递面故障期间每一轮、每个调用都会失败，逐条写日志随调用量放大；失败次数由 metrics 计数，
/// 每个调用点每个窗口只写一条，并带上窗口内被省略的次数。
pub(crate) struct LogGate {
    window: Mutex<Window>,
}

struct Window {
    logged_at: Option<Instant>,
    suppressed: u64,
}

impl LogGate {
    pub(crate) const fn new() -> Self {
        Self {
            window: Mutex::new(Window {
                logged_at: None,
                suppressed: 0,
            }),
        }
    }

    /// 返回 `Some(省略次数)` 表示本次应写日志。
    pub(crate) fn admit(&self) -> Option<u64> {
        self.admit_at(Instant::now())
    }

    fn admit_at(&self, now: Instant) -> Option<u64> {
        let mut window = self.window.lock().unwrap_or_else(PoisonError::into_inner);
        if window
            .logged_at
            .is_some_and(|logged_at| now.duration_since(logged_at) < WINDOW)
        {
            window.suppressed += 1;
            return None;
        }
        window.logged_at = Some(now);
        Some(std::mem::take(&mut window.suppressed))
    }
}

#[cfg(test)]
mod tests {
    use super::{LogGate, WINDOW};
    use std::time::Instant;

    #[test]
    fn a_burst_logs_once_per_window_and_reports_the_suppressed_count() {
        let gate = LogGate::new();
        let start = Instant::now();
        assert_eq!(gate.admit_at(start), Some(0));
        for _ in 0..5 {
            assert_eq!(gate.admit_at(start), None);
        }
        assert_eq!(gate.admit_at(start + WINDOW), Some(5));
        assert_eq!(gate.admit_at(start + WINDOW), None);
        assert_eq!(gate.admit_at(start + WINDOW * 2), Some(1));
    }
}
