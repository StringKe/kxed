use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 过载类拒绝随流量逐条放大，日志按窗口限流：每个窗口放行一条，其余只累计，下一条携带被压制的数量。
pub(crate) struct LogWindow {
    interval: Duration,
    state: Mutex<WindowState>,
}

struct WindowState {
    last: Option<Instant>,
    suppressed: u64,
}

impl LogWindow {
    pub(crate) const fn new(interval: Duration) -> Self {
        Self {
            interval,
            state: Mutex::new(WindowState {
                last: None,
                suppressed: 0,
            }),
        }
    }

    /// 放行时返回窗口内被压制的次数，压制时返回 `None`。
    pub(crate) fn admit(&self, now: Instant) -> Option<u64> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let quiet = state
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < self.interval);
        if quiet {
            state.suppressed += 1;
            return None;
        }
        state.last = Some(now);
        Some(std::mem::take(&mut state.suppressed))
    }
}

/// 按 key 各自限流：一条持续出错的路由不能挤掉其他路由的日志。key 是路由模板加 `unmatched`，集合有界。
pub(crate) struct KeyedLogWindow {
    interval: Duration,
    states: Mutex<HashMap<Box<str>, WindowState>>,
}

impl KeyedLogWindow {
    pub(crate) fn new(interval: Duration) -> Self {
        Self {
            interval,
            states: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn admit(&self, key: &str, now: Instant) -> Option<u64> {
        let mut states = self.states.lock().unwrap_or_else(PoisonError::into_inner);
        let state = match states.get_mut(key) {
            Some(state) => state,
            None => states.entry(key.into()).or_insert(WindowState {
                last: None,
                suppressed: 0,
            }),
        };
        let quiet = state
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < self.interval);
        if quiet {
            state.suppressed += 1;
            return None;
        }
        state.last = Some(now);
        Some(std::mem::take(&mut state.suppressed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_key_has_its_own_window() {
        let windows = KeyedLogWindow::new(Duration::from_secs(10));
        let start = Instant::now();
        assert_eq!(windows.admit("/a", start), Some(0));
        assert_eq!(windows.admit("/a", start), None);
        assert_eq!(windows.admit("/b", start), Some(0));
        assert_eq!(
            windows.admit("/a", start + Duration::from_secs(10)),
            Some(1)
        );
    }

    #[test]
    fn one_entry_per_window_carries_the_suppressed_count() {
        let window = LogWindow::new(Duration::from_secs(10));
        let start = Instant::now();
        assert_eq!(window.admit(start), Some(0));
        for _ in 0..4 {
            assert_eq!(window.admit(start + Duration::from_secs(1)), None);
        }
        assert_eq!(window.admit(start + Duration::from_secs(10)), Some(4));
        assert_eq!(window.admit(start + Duration::from_secs(11)), None);
    }
}
