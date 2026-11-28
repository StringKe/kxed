use crate::task::sync::atomic::{AtomicUsize, Ordering};
use crate::task::sync::Arc as SyncArc;
use std::sync::Arc;
use tokio::sync::{Notify, OwnedSemaphorePermit};

/// 远端执行在接收侧持有的额度：随 handler 真实寿命释放，`_in_flight` 将入站远端执行纳入 `drain_for` 记账。
pub(crate) struct RemoteAdmission {
    pub _payload: crate::task::capacity::CapacityLease,
    pub _result: crate::task::capacity::CapacityLease,
    pub _running: OwnedSemaphorePermit,
    pub _queue: super::queue_slots::QueueSlot,
    pub _in_flight: InflightGuard,
}

/// `Entry`、远端执行与持久领取共用的在途计数：`drain_for` 以它归零作为可以收尾的判据。
pub(crate) struct Inflight {
    count: AtomicUsize,
}

impl Inflight {
    pub fn new() -> SyncArc<Self> {
        SyncArc::new(Self {
            count: AtomicUsize::new(0),
        })
    }

    pub fn add(&self) {
        self.count.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn remove(&self) {
        let previous = self.count.fetch_sub(1, Ordering::AcqRel);
        debug_assert!(
            previous > 0,
            "released inflight without a matching reservation"
        );
    }

    pub fn count(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }
}

/// `Entry` 之外的 inflight 记账：远端执行不创建 `Entry`，靠此守卫与 `Entry` 共用计数器和 idle 通知。
pub(crate) struct InflightGuard {
    inflight: SyncArc<Inflight>,
    idle: Arc<Notify>,
}

impl InflightGuard {
    pub fn new(inflight: SyncArc<Inflight>, idle: Arc<Notify>) -> Self {
        inflight.add();
        Self { inflight, idle }
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        self.inflight.remove();
        self.idle.notify_waiters();
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::Inflight;
    use crate::task::entry::Terminal;
    use loom::sync::Arc;
    use loom::thread;

    /// 两条终结路径与一个普通 guard 并发：先计的两次在途恰好各归还一次。
    #[test]
    fn concurrent_releases_account_for_every_reservation_once() {
        loom::model(|| {
            let inflight = Inflight::new();
            inflight.add();
            let terminal = Arc::new(Terminal::new(inflight.clone()));
            let other = terminal.clone();
            let first = thread::spawn(move || terminal.begin_terminal());
            let second = thread::spawn(move || other.begin_terminal());
            let released = usize::from(first.join().unwrap()) + usize::from(second.join().unwrap());
            assert_eq!(released, 1);
            assert_eq!(inflight.count(), 0);
        });
    }
}
