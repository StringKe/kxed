//! 按 key 限频的日志闸门：同一个 key 在窗口内只放行一条，被压下的条数在下一次放行时带出，
//! 精确计数仍由 metrics 承担。

use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

const WINDOW: Duration = Duration::from_secs(10);

/// owner 侧日志的事件类别；与命名空间一起组成限频 key，一类故障刷屏不会压掉另一类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum OwnerLog {
    ActivateFailed,
    CallPanic,
    NotifyPanic,
    CallTimeout,
    NotifyTimeout,
    CallEncode,
    NotifyEncode,
    NotifyBusiness,
    TickError,
    TickPanic,
    DeactivatePanic,
    DeactivateForced,
}

struct Entry {
    last: Instant,
    suppressed: u64,
}

/// key 的个数由编译期声明的 Resident 类型数与 [`OwnerLog`] 的变体数限定。
#[derive(Default)]
pub(crate) struct LogGate {
    entries: Mutex<HashMap<(&'static str, OwnerLog), Entry>>,
}

impl LogGate {
    /// 放行时返回自上次放行以来被压下的条数；`None` 表示本条应被压下。
    pub(crate) fn admit(
        &self,
        namespace: &'static str,
        event: OwnerLog,
        now: Instant,
    ) -> Option<u64> {
        let mut entries = self.entries.lock();
        let Some(entry) = entries.get_mut(&(namespace, event)) else {
            entries.insert(
                (namespace, event),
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
        let panic = OwnerLog::CallPanic;
        assert_eq!(gate.admit("ns.a", panic, start), Some(0));
        for _ in 0..50 {
            assert_eq!(
                gate.admit("ns.a", panic, start + Duration::from_secs(1)),
                None
            );
        }
        let later = start + Duration::from_secs(1);
        assert_eq!(gate.admit("ns.b", panic, later), Some(0));
        assert_eq!(gate.admit("ns.a", OwnerLog::CallTimeout, later), Some(0));
        assert_eq!(gate.admit("ns.a", OwnerLog::NotifyPanic, later), Some(0));
        assert_eq!(gate.admit("ns.a", panic, start + WINDOW), Some(50));
        assert_eq!(gate.admit("ns.a", panic, start + WINDOW), None);
    }
}
