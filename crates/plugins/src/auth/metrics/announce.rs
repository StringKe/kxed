//! 限频日志时间窗：每个时间窗内至多放行一条日志，期间抑制的次数累计至下一次放行时一并输出。

use crate::auth::sync::atomic::{AtomicU64, Ordering};
use crate::auth::sync::Mutex;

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

    /// 登记一次触发；返回 `Some(suppressed)` 表示本窗口首次到期应输出日志及此前累计抑制的次数。
    pub(crate) fn enter(&self, now: u64, window: u64) -> Option<u64> {
        let due = || now >= self.next_log.load(Ordering::Acquire);
        if due() {
            let _turn = self.turn.lock();
            if due() {
                // 先原子取出累计计数再推进窗口截止时刻，推进后的并发触发计入下一窗口。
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

    /// 同一窗口内的并发触发仅放行一条日志，其余累计到 `suppressed`，计数不丢失。
    #[test]
    fn concurrent_hits_log_once_and_keep_every_count() {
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
