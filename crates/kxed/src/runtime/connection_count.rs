use crate::sync::atomic::{AtomicU64, Ordering};
use crate::sync::Mutex;

/// 连接数向 Fabric 的发布：增减仍走原子计数，发布在锁里读计数，最后写下的值一定是最新计数。
/// 不能改成「单飞标志 + 无锁复查」：被抢先返回的增减不会自己补发，发布者的复查又可能读到增减之前的先前读数，Fabric 上的连接数就停在过时计数，直到下一次增减。
pub(crate) struct ConnectionCounts {
    count: AtomicU64,
    publishing: Mutex<()>,
}

impl ConnectionCounts {
    pub(super) fn new() -> Self {
        Self {
            count: AtomicU64::new(0),
            publishing: Mutex::new(()),
        }
    }

    pub(super) fn count(&self) -> u64 {
        self.count.load(Ordering::Acquire)
    }

    pub(super) fn add(&self, added: u64) {
        if added == 0 {
            return;
        }
        let mut current = self.count.load(Ordering::Acquire);
        while let Err(observed) = self.count.compare_exchange_weak(
            current,
            current.saturating_add(added),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            current = observed;
        }
    }

    pub(super) fn sub(&self, removed: u64) {
        if removed == 0 {
            return;
        }
        let mut current = self.count.load(Ordering::Acquire);
        while let Err(observed) = self.count.compare_exchange_weak(
            current,
            current.saturating_sub(removed),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            current = observed;
        }
    }

    pub(super) fn publish(&self, publish: impl FnOnce(u64)) {
        let _publishing = self.publishing.lock();
        publish(self.count.load(Ordering::Acquire));
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::ConnectionCounts;
    use loom::sync::{Arc, Mutex};
    use loom::thread;

    /// 增减与发布交错后，Fabric 上最后一次写下的值必须等于最终计数：被抢先返回的增减要由接下来持锁的发布带出去，不能留下落后一拍的快照。
    #[test]
    fn the_last_published_count_matches_the_final_count() {
        loom::model(|| {
            let counts = Arc::new(ConnectionCounts::new());
            let published = Arc::new(Mutex::new(Vec::new()));
            let mut workers = Vec::new();
            for (added, removed) in [(2_u64, 0_u64), (3, 0), (0, 1)] {
                let counts = counts.clone();
                let published = published.clone();
                workers.push(thread::spawn(move || {
                    counts.add(added);
                    counts.sub(removed);
                    counts.publish(|count| published.lock().unwrap().push(count));
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
            let final_count = counts.count();
            assert_eq!(*published.lock().unwrap().last().unwrap(), final_count);
        });
    }
}
