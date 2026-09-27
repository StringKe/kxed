use kxed_core::GuardName;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(10);

/// GuardAccess 故障期间每个请求都会失败，逐条 warn 会随请求量放大；次数已由 metrics 计数，
/// 日志每个 guard 每个窗口只写一条，并带上窗口内被省略的次数。
pub(crate) struct UnavailableLog {
    guards: BTreeMap<GuardName, Mutex<Window>>,
}

#[derive(Default)]
struct Window {
    logged_at: Option<Instant>,
    suppressed: u64,
}

impl UnavailableLog {
    pub(crate) fn new<'a>(guards: impl Iterator<Item = &'a GuardName>) -> Self {
        Self {
            guards: guards
                .map(|guard| (guard.clone(), Mutex::default()))
                .collect(),
        }
    }

    /// 返回 `Some(省略次数)` 表示本次应写日志。
    pub(crate) fn admit(&self, guard: &str) -> Option<u64> {
        let Some(window) = self.guards.get(guard) else {
            return Some(0);
        };
        let mut window = window.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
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
