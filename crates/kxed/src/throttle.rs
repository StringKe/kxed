//! 全进程单条 warn 的限频窗口。窗口按调用方注入的秒数判断，模型因此不依赖系统时钟。

use crate::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) struct Throttle {
    window_secs: u64,
    last: AtomicU64,
}

impl Throttle {
    pub(crate) fn new(window_secs: u64) -> Self {
        Self {
            window_secs,
            last: AtomicU64::new(0),
        }
    }

    /// 距上次放行满一个窗口才放行；先前读数被别的线程抢先改写时放弃这一条，同一窗口只有一个放行者。
    pub(crate) fn due(&self, now_secs: u64) -> bool {
        let last = self.last.load(Ordering::Relaxed);
        now_secs >= last.saturating_add(self.window_secs)
            && self
                .last
                .compare_exchange(last, now_secs, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
    }

    pub(crate) fn due_now(&self) -> bool {
        self.due(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs()),
        )
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::Throttle;
    use loom::sync::Arc;
    use loom::thread;

    /// 同一秒里的并发调用只放行一条：拿到同一先前读数的线程不能都认为窗口已过。
    #[test]
    fn only_one_caller_in_the_same_window_is_admitted() {
        loom::model(|| {
            let throttle = Arc::new(Throttle::new(10));
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let throttle = throttle.clone();
                    thread::spawn(move || throttle.due(10))
                })
                .collect();
            let admitted = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .filter(|admitted| *admitted)
                .count();
            assert_eq!(admitted, 1);
        });
    }
}
