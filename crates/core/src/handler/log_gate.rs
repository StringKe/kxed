use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Window {
    logged_at: Option<Instant>,
    suppressed: u64,
}

/// ENOSPC、EROFS 或依赖持续超时期间每个请求都会失败，逐条日志随请求量放大：同一类错误每个窗口只放行一条。
/// key 是有限的错误类别，表不会无界增长。
pub(crate) struct LogGate<K> {
    window: Duration,
    windows: Mutex<HashMap<K, Window>>,
}

impl<K: Eq + Hash> LogGate<K> {
    pub(crate) fn new() -> Self {
        Self::with_window(WINDOW)
    }

    pub(crate) fn with_window(window: Duration) -> Self {
        Self {
            window,
            windows: Mutex::new(HashMap::new()),
        }
    }

    /// 返回 `Some(窗口内省略的条数)` 表示本次应写日志。
    pub(crate) fn admit(&self, key: K, now: Instant) -> Option<u64> {
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        let window = windows.entry(key).or_default();
        if window
            .logged_at
            .is_some_and(|logged_at| now.saturating_duration_since(logged_at) < self.window)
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
    use super::*;
    use std::io::ErrorKind;

    #[test]
    fn each_kind_logs_once_per_window_and_reports_what_it_skipped() {
        let gate = LogGate::new();
        let start = Instant::now();
        assert_eq!(gate.admit(ErrorKind::StorageFull, start), Some(0));
        assert_eq!(gate.admit(ErrorKind::StorageFull, start), None);
        assert_eq!(gate.admit(ErrorKind::StorageFull, start + WINDOW / 2), None);
        assert_eq!(gate.admit(ErrorKind::ReadOnlyFilesystem, start), Some(0));
        assert_eq!(gate.admit(ErrorKind::StorageFull, start + WINDOW), Some(2));
        assert_eq!(gate.admit(ErrorKind::StorageFull, start + WINDOW), None);
    }
}
