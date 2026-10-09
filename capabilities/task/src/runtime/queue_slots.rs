use crate::QueueSettings;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

/// 配置过或被 `#[task(queue)]` 声明过的队列各一个计数器；未单独配置的 `default` 只受全局执行槽约束。
/// 声明在启动注册时追加，之后只读。
pub(crate) struct QueueSlots(RwLock<BTreeMap<String, Arc<Slot>>>);

struct Slot {
    limit: usize,
    consume: bool,
    used: AtomicUsize,
}

/// 占用一个队列名额，析构时交还；未配置的队列持有空名额。
pub(crate) struct QueueSlot(Option<Arc<Slot>>);

impl QueueSlots {
    pub fn new(queues: &[QueueSettings]) -> Self {
        let slots = queues
            .iter()
            .map(|queue| {
                let slot = Slot {
                    limit: queue.concurrency,
                    consume: queue.consume,
                    used: AtomicUsize::new(0),
                };
                (queue.name.clone(), Arc::new(slot))
            })
            .collect();
        Self(RwLock::new(slots))
    }

    /// 声明过但没有配置的队列按 `concurrency` 建一个计数器；已配置的保持配置值。
    pub fn declare(&self, name: &str, concurrency: usize) {
        let mut slots = self.0.write().unwrap_or_else(|error| error.into_inner());
        slots.entry(name.to_owned()).or_insert_with(|| {
            Arc::new(Slot {
                limit: concurrency,
                consume: true,
                used: AtomicUsize::new(0),
            })
        });
    }

    fn get(&self, queue: &str) -> Option<Arc<Slot>> {
        let slots = self.0.read().unwrap_or_else(|error| error.into_inner());
        slots.get(queue).cloned()
    }

    /// `None` 表示不属于任何队列（图 root），总能执行。
    pub fn try_acquire(&self, queue: Option<&str>) -> Option<QueueSlot> {
        let Some(slot) = queue.and_then(|queue| self.get(queue)) else {
            return Some(QueueSlot(None));
        };
        slot.used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                (used < slot.limit).then_some(used + 1)
            })
            .ok()
            .map(|_| QueueSlot(Some(slot)))
    }

    /// 队列剩余名额；未配置的队列不设上限。
    pub fn available(&self, queue: &str) -> usize {
        self.get(queue).map_or(usize::MAX, |slot| {
            slot.limit.saturating_sub(slot.used.load(Ordering::Acquire))
        })
    }

    /// 本进程从持久存储领取的队列与各自并发，按名字排序。
    pub fn consumed(&self) -> Vec<(String, usize)> {
        let slots = self.0.read().unwrap_or_else(|error| error.into_inner());
        slots
            .iter()
            .filter(|(_, slot)| slot.consume)
            .map(|(name, slot)| (name.clone(), slot.limit))
            .collect()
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

    #[test]
    fn a_declared_queue_gets_the_default_bound_and_keeps_a_configured_one() {
        let slots = QueueSlots::new(&[QueueSettings::new("mail", 2).with_consume(false)]);
        slots.declare("reports", 3);
        slots.declare("mail", 9);
        assert_eq!(slots.available("reports"), 3);
        assert_eq!(slots.available("mail"), 2);
        assert_eq!(slots.consumed(), vec![("reports".to_owned(), 3)]);
    }
}
