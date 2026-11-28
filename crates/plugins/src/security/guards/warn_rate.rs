//! 进程级固定窗口告警限频器：并发调用下每个窗口仅放行唯一一次 CAS 成功的调用。

use crate::security::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct WarnRate {
    next: AtomicU64,
}

impl WarnRate {
    #[cfg(not(all(kxed_loom, test)))]
    pub(crate) const fn new() -> Self {
        Self {
            next: AtomicU64::new(0),
        }
    }

    #[cfg(all(kxed_loom, test))]
    pub(crate) fn new() -> Self {
        Self {
            next: AtomicU64::new(0),
        }
    }

    pub(crate) fn admit(&self, now: u64, window: u64) -> bool {
        let due = self.next.load(Ordering::Acquire);
        now >= due
            && self
                .next
                .compare_exchange(due, now + window, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::WarnRate;
    use loom::sync::Arc;
    use loom::thread;

    #[test]
    fn only_one_warning_in_the_same_window_is_admitted() {
        loom::model(|| {
            let rate = Arc::new(WarnRate::new());
            let callers: Vec<_> = (0..2)
                .map(|_| {
                    let rate = rate.clone();
                    thread::spawn(move || rate.admit(100, 60))
                })
                .collect();
            let admitted = callers
                .into_iter()
                .map(|caller| caller.join().unwrap())
                .filter(|admitted| *admitted)
                .count();
            assert_eq!(admitted, 1);
        });
    }
}
