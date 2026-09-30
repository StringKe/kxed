//! 按 key 限频的日志闸门：同一个 key 在窗口内只放行一条，被压下的条数在下一次放行时带出，
//! 精确计数仍由 metrics 承担。

use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

const WINDOW: Duration = Duration::from_secs(10);

struct Entry {
    last: Instant,
    suppressed: u64,
}

/// key 取 `&'static str`（Resident 命名空间），个数由编译期声明的类型数限定。
#[derive(Default)]
pub(crate) struct LogGate {
    entries: Mutex<HashMap<&'static str, Entry>>,
}

impl LogGate {
    /// 放行时返回自上次放行以来被压下的条数；`None` 表示本条应被压下。
    pub(crate) fn admit(&self, key: &'static str, now: Instant) -> Option<u64> {
        let mut entries = self.entries.lock();
        let Some(entry) = entries.get_mut(key) else {
            entries.insert(
                key,
                Entry {
                    last: now,
                    suppressed: 0,
                },
            );
            return Some(0);
        };
        if now.saturating_duration_since(entry.last) >= WINDOW {
            let suppressed = std::mem::take(&mut entry.suppressed);
            entry.last = now;
            return Some(suppressed);
        }
        entry.suppressed += 1;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_logs_once_per_window_and_reports_what_was_suppressed() {
        let gate = LogGate::default();
        let start = Instant::now();
        assert_eq!(gate.admit("ns.a", start), Some(0));
        for _ in 0..50 {
            assert_eq!(gate.admit("ns.a", start + Duration::from_secs(1)), None);
        }
        assert_eq!(gate.admit("ns.b", start + Duration::from_secs(1)), Some(0));
        assert_eq!(gate.admit("ns.a", start + WINDOW), Some(50));
        assert_eq!(gate.admit("ns.a", start + WINDOW), None);
    }
}
