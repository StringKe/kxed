use crate::task::sync::atomic::{AtomicU64, Ordering};
use crate::task::sync::Mutex;
use std::sync::OnceLock;

static THROTTLE: OnceLock<Throttle> = OnceLock::new();

/// 两个计数器加一把轮次锁的双重检查限频：只有推进窗口的那一条写 warn。
pub(super) struct Throttle {
    next: AtomicU64,
    suppressed: AtomicU64,
    turn: Mutex<()>,
}

impl Throttle {
    pub(super) fn new() -> Self {
        Self {
            next: AtomicU64::new(0),
            suppressed: AtomicU64::new(0),
            turn: Mutex::new(()),
        }
    }

    /// 返回 `Some` 表示这一条应当 warn，值是上一窗口被抑制的条数；窗口未到期的失败只计数。
    pub(super) fn record(&self, now: u64, interval: u64) -> Option<u64> {
        let due = || now >= self.next.load(Ordering::Acquire);
        if due() {
            // 先取走计数再推进时刻：推进之后的失败只进入下一条日志的计数。
            let _turn = self
                .turn
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if due() {
                let suppressed = self.suppressed.swap(0, Ordering::AcqRel);
                self.next
                    .store(now.saturating_add(interval), Ordering::Release);
                return Some(suppressed);
            }
        }
        self.suppressed.fetch_add(1, Ordering::AcqRel);
        None
    }
}

pub(super) fn throttle() -> &'static Throttle {
    THROTTLE.get_or_init(Throttle::new)
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::Throttle;
    use loom::sync::Arc;
    use loom::thread;

    /// 同一窗口的并发失败至多一条 warn，其余进入下一次的 suppressed，失败总数不丢。
    #[test]
    fn one_warning_per_window_and_every_failure_is_counted() {
        loom::model(|| {
            let throttle = Arc::new(Throttle::new());
            let fail = || {
                let throttle = throttle.clone();
                thread::spawn(move || throttle.record(1_000, 30_000))
            };
            let first = fail();
            let second = fail();
            let first = first.join().unwrap();
            let second = second.join().unwrap();
            let mut warned = 0;
            let mut suppressed = 0;
            for outcome in [first, second] {
                if let Some(count) = outcome {
                    warned += 1;
                    suppressed += count;
                }
            }
            assert!(warned <= 1, "one window wrote {warned} warnings");
            // 窗口到期后收尾，把剩余计数取出来。
            let closing = throttle
                .record(1_000_000, 30_000)
                .expect("closing window warns");
            assert_eq!(warned + 1 + suppressed + closing, 3);
        });
    }
}
