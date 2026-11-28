//! 通道排队字节预算：生产者持锁记入，消费者的消息 Drop 时无锁归还。

use crate::livecell::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

pub(crate) struct QueuedBudget {
    queued: AtomicUsize,
}

impl QueuedBudget {
    pub(crate) fn new() -> Self {
        Self {
            queued: AtomicUsize::new(0),
        }
    }

    pub(crate) fn used(&self) -> usize {
        self.queued.load(Ordering::Acquire)
    }

    pub(crate) fn charge(self: &Arc<Self>, bytes: usize) -> QueuedCharge {
        self.queued.fetch_add(bytes, Ordering::AcqRel);
        QueuedCharge {
            budget: Arc::clone(self),
            bytes,
        }
    }
}

impl Default for QueuedBudget {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) struct QueuedCharge {
    budget: Arc<QueuedBudget>,
    bytes: usize,
}

impl Drop for QueuedCharge {
    fn drop(&mut self) {
        self.budget.queued.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::QueuedBudget;
    use loom::thread;
    use std::sync::Arc;

    /// 两个生产者同时记入并归还之后预算回到 0，记入的值在归还前一直可见。
    #[test]
    fn charges_add_up_and_drain_to_zero() {
        loom::model(|| {
            let budget = Arc::new(QueuedBudget::new());
            let workers = [4_usize, 6].map(|bytes| {
                let budget = budget.clone();
                thread::spawn(move || {
                    let charge = budget.charge(bytes);
                    assert!(budget.used() >= bytes);
                    assert!(budget.used() <= 10);
                    drop(charge);
                })
            });
            for worker in workers {
                worker.join().unwrap();
            }
            assert_eq!(budget.used(), 0);
        });
    }
}
