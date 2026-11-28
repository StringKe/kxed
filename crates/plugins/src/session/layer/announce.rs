//! 存储故障日志限频窗口：每个时间窗口至多输出一条日志，并将期间抑制的次数累计到下一条日志。

use crate::session::sync::atomic::{AtomicU64, Ordering};
use crate::session::sync::Mutex;

pub(crate) struct Announce {
    next_log: AtomicU64,
    suppressed: AtomicU64,
    turn: Mutex<()>,
}

impl Announce {
    #[cfg(not(all(kxed_loom, test)))]
    pub(crate) const fn new() -> Self {
        Self {
            next_log: AtomicU64::new(0),
            suppressed: AtomicU64::new(0),
            turn: Mutex::new(()),
        }
    }

    #[cfg(all(kxed_loom, test))]
    pub(crate) fn new() -> Self {
        Self {
            next_log: AtomicU64::new(0),
            suppressed: AtomicU64::new(0),
            turn: Mutex::new(()),
        }
    }

    /// 登记一次故障；返回 `Some(suppressed)` 时由当前调用输出日志并附带上一窗口抑制的次数。
    pub(crate) fn enter(&self, now: u64, window: u64) -> Option<u64> {
        let due = || now >= self.next_log.load(Ordering::Acquire);
        if due() {
            let _turn = self.turn.lock();
            if due() {
                let suppressed = self.suppressed.swap(0, Ordering::AcqRel);
                self.next_log.store(now + window, Ordering::Release);
                return Some(suppressed);
            }
        }
        self.suppressed.fetch_add(1, Ordering::AcqRel);
        None
    }

    #[cfg(all(test, kxed_loom))]
    pub(crate) fn suppressed(&self) -> u64 {
        self.suppressed.load(Ordering::Relaxed)
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::Announce;
    use loom::sync::Arc;
    use loom::thread;

    const WINDOW: u64 = 10;

    /// 同一窗口的并发失败只输出一条日志，其余计入 suppressed，总次数不丢。
    #[test]
    fn concurrent_failures_log_once_and_keep_every_count() {
        loom::model(|| {
            let announce = Arc::new(Announce::new());
            let callers: Vec<_> = (0..2)
                .map(|_| {
                    let announce = announce.clone();
                    thread::spawn(move || announce.enter(10, WINDOW))
                })
                .collect();
            let outcomes: Vec<_> = callers
                .into_iter()
                .map(|caller| caller.join().unwrap())
                .collect();
            let logged: Vec<u64> = outcomes.iter().flatten().copied().collect();
            assert_eq!(logged.len(), 1, "同一窗口只有一条日志：{outcomes:?}");
            let omitted = outcomes.iter().filter(|outcome| outcome.is_none()).count() as u64;
            assert_eq!(logged[0] + announce.suppressed() + omitted, 2);
        });
    }
}
