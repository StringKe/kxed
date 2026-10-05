use crate::QueueSettings;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 配置过并发的队列各一个计数器；未配置的队列（含未单独配置的 `default`）只受全局执行槽约束。
pub(crate) struct QueueSlots(HashMap<String, Arc<Slot>>);

struct Slot {
    limit: usize,
    used: AtomicUsize,
}

/// 占用一个队列名额，析构时交还；未配置的队列持有空名额。
pub(crate) struct QueueSlot(Option<Arc<Slot>>);

impl QueueSlots {
    pub fn new(queues: &[QueueSettings]) -> Self {
        Self(
            queues
                .iter()
                .map(|queue| {
                    let slot = Slot {
                        limit: queue.concurrency,
                        used: AtomicUsize::new(0),
                    };
                    (queue.name.clone(), Arc::new(slot))
                })
                .collect(),
        )
    }

    /// `None` 表示不属于任何队列（图 root），总能执行。
    pub fn try_acquire(&self, queue: Option<&str>) -> Option<QueueSlot> {
        let Some(slot) = queue.and_then(|queue| self.0.get(queue)) else {
            return Some(QueueSlot(None));
        };
        slot.used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                (used < slot.limit).then_some(used + 1)
            })
            .ok()
            .map(|_| QueueSlot(Some(slot.clone())))
    }

    /// 队列剩余名额；未配置的队列不设上限。
    pub fn available(&self, queue: &str) -> usize {
        self.0.get(queue).map_or(usize::MAX, |slot| {
            slot.limit.saturating_sub(slot.used.load(Ordering::Acquire))
        })
    }
}

impl Drop for QueueSlot {
    fn drop(&mut self) {
        if let Some(slot) = self.0.take() {
            slot.used.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_queues_are_bounded_and_others_are_not() {
        let slots = QueueSlots::new(&[QueueSettings::new("reports", 2)]);
        let first = slots.try_acquire(Some("reports")).unwrap();
        let _second = slots.try_acquire(Some("reports")).unwrap();
        assert!(slots.try_acquire(Some("reports")).is_none());
        assert_eq!(slots.available("reports"), 0);
        drop(first);
        assert_eq!(slots.available("reports"), 1);
        assert!(slots.try_acquire(Some("reports")).is_some());
        assert!(slots.try_acquire(Some("default")).is_some());
        assert!(slots.try_acquire(None).is_some());
        assert_eq!(slots.available("default"), usize::MAX);
    }
}
