use crate::task::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use crate::task::sync::{Arc, RwLock};
use crate::task::QueueSettings;
use std::collections::{BTreeMap, BTreeSet};

/// 配置过或被 `#[task(queue)]` 声明过的队列各一个计数器；未单独配置的 `default` 只受全局执行槽约束。
/// 声明在启动注册时追加；运行期控制只改暂停标志与并发上限，被控制却没有计数器的队列补一个不设上限的。
pub(crate) struct QueueSlots(RwLock<BTreeMap<String, Arc<Slot>>>);

struct Slot {
    /// 配置或声明给出的并发；运行期覆盖撤销后回到它。
    configured: usize,
    limit: AtomicUsize,
    consume: bool,
    /// 只为承接运行期控制而建，不是一条独立的领取 lane。
    implicit: bool,
    paused: AtomicBool,
    used: AtomicUsize,
}

impl Slot {
    fn new(concurrency: usize, consume: bool, implicit: bool) -> Arc<Self> {
        Arc::new(Self {
            configured: concurrency,
            limit: AtomicUsize::new(concurrency),
            consume,
            implicit,
            paused: AtomicBool::new(false),
            used: AtomicUsize::new(0),
        })
    }
}

/// 占用一个队列名额，析构时交还；未配置的队列持有空名额。
pub(crate) struct QueueSlot(Option<Arc<Slot>>);

/// 一个队列在本进程的当前状态，`TaskService::queue_states` 据此汇报。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QueueSlotState {
    pub name: String,
    pub paused: bool,
    pub concurrency: usize,
    pub configured: usize,
    pub consume: bool,
    pub running: usize,
}

impl QueueSlots {
    pub fn new(queues: &[QueueSettings]) -> Self {
        let slots = queues
            .iter()
            .map(|queue| {
                let slot = Slot::new(queue.concurrency, queue.consume, false);
                (queue.name.clone(), slot)
            })
            .collect();
        Self(RwLock::new(slots))
    }

    /// 声明过但没有配置的队列按 `concurrency` 建一个计数器；已配置的保持配置值。
    /// 先于声明被运行期控制建出的计数器换成声明的，暂停状态保留，并发覆盖在下一次应用控制行时恢复。
    pub fn declare(&self, name: &str, concurrency: usize) {
        let mut slots = self.0.write().unwrap_or_else(|error| error.into_inner());
        let slot = slots
            .entry(name.to_owned())
            .or_insert_with(|| Slot::new(concurrency, true, false));
        if slot.implicit {
            let declared = Slot::new(concurrency, true, false);
            let paused = slot.paused.load(Ordering::Acquire);
            declared.paused.store(paused, Ordering::Release);
            *slot = declared;
        }
    }

    fn get(&self, queue: &str) -> Option<Arc<Slot>> {
        let slots = self.0.read().unwrap_or_else(|error| error.into_inner());
        slots.get(queue).cloned()
    }

    /// `None` 表示不属于任何队列（图 root），总能执行；暂停的队列取不到名额，在执行的不受影响。
    pub fn try_acquire(&self, queue: Option<&str>) -> Option<QueueSlot> {
        let Some(slot) = queue.and_then(|queue| self.get(queue)) else {
            return Some(QueueSlot(None));
        };
        if slot.paused.load(Ordering::Acquire) {
            return None;
        }
        let limit = slot.limit.load(Ordering::Acquire);
        let mut used = slot.used.load(Ordering::Acquire);
        while used < limit {
            match slot.used.compare_exchange_weak(
                used,
                used + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(QueueSlot(Some(slot))),
                Err(observed) => used = observed,
            }
        }
        None
    }

    /// 队列剩余名额；未配置的队列不设上限，暂停的队列为 0。
    pub fn available(&self, queue: &str) -> usize {
        self.get(queue).map_or(usize::MAX, |slot| {
            if slot.paused.load(Ordering::Acquire) {
                return 0;
            }
            let limit = slot.limit.load(Ordering::Acquire);
            limit.saturating_sub(slot.used.load(Ordering::Acquire))
        })
    }

    /// 队列当前的并发上限；未配置的队列不设上限。
    pub fn limit(&self, queue: &str) -> usize {
        self.get(queue)
            .map_or(usize::MAX, |slot| slot.limit.load(Ordering::Acquire))
    }

    /// 本进程从持久存储领取的队列与各自配置的并发，按名字排序。
    pub fn consumed(&self) -> Vec<(String, usize)> {
        let slots = self.0.read().unwrap_or_else(|error| error.into_inner());
        slots
            .iter()
            .filter(|(_, slot)| slot.consume && !slot.implicit)
            .map(|(name, slot)| (name.clone(), slot.configured))
            .collect()
    }

    /// 把运行期控制的当前结论应用到本机：`paused` 之外的队列恢复领取，`limits` 之外的回到配置的并发。
    /// 有队列解除暂停或调高了并发时返回 true，调用方据此唤醒调度器取出排队的 Task。
    pub fn apply(&self, paused: &BTreeSet<String>, limits: &BTreeMap<String, usize>) -> bool {
        let mut slots = self.0.write().unwrap_or_else(|error| error.into_inner());
        for name in paused.iter().chain(limits.keys()) {
            slots
                .entry(name.clone())
                .or_insert_with(|| Slot::new(usize::MAX, true, true));
        }
        let mut opened = false;
        for (name, slot) in slots.iter() {
            let pause = paused.contains(name);
            opened |= slot.paused.swap(pause, Ordering::AcqRel) && !pause;
            let limit = limits.get(name).copied().unwrap_or(slot.configured);
            opened |= slot.limit.swap(limit, Ordering::AcqRel) < limit;
        }
        opened
    }

    pub fn states(&self) -> Vec<QueueSlotState> {
        let slots = self.0.read().unwrap_or_else(|error| error.into_inner());
        slots
            .iter()
            .map(|(name, slot)| QueueSlotState {
                name: name.clone(),
                paused: slot.paused.load(Ordering::Acquire),
                concurrency: slot.limit.load(Ordering::Acquire),
                configured: slot.configured,
                consume: slot.consume,
                running: slot.used.load(Ordering::Acquire),
            })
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

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::QueueSlots;
    use crate::task::QueueSettings;
    use loom::sync::Arc;
    use loom::thread;

    /// limit 为 1 时并发取用恰有一方成功，持有期间看不到余量，释放后名额回到 1。
    #[test]
    fn a_single_slot_is_granted_to_one_claimer_and_returns_after_release() {
        loom::model(|| {
            let slots = Arc::new(QueueSlots::new(&[QueueSettings::new("reports", 1)]));
            let claim = || {
                let slots = slots.clone();
                thread::spawn(move || {
                    let held = slots.try_acquire(Some("reports"));
                    if held.is_some() {
                        assert_eq!(slots.available("reports"), 0);
                    }
                    held
                })
            };
            let first = claim();
            let second = claim();
            let first = first.join().unwrap();
            let second = second.join().unwrap();
            assert!(first.is_some() ^ second.is_some());
            drop(first);
            drop(second);
            assert_eq!(slots.available("reports"), 1);
        });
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

    #[test]
    fn a_paused_queue_admits_nothing_and_keeps_what_is_running() {
        let slots = QueueSlots::new(&[QueueSettings::new("reports", 2)]);
        let running = slots.try_acquire(Some("reports")).unwrap();
        let paused = BTreeSet::from(["reports".to_owned(), "default".to_owned()]);
        slots.apply(&paused, &BTreeMap::new());
        assert!(slots.try_acquire(Some("reports")).is_none());
        assert!(slots.try_acquire(Some("default")).is_none());
        assert_eq!(slots.available("reports"), 0);
        assert_eq!(slots.available("default"), 0);
        let reports = &slots.states()[1];
        assert_eq!((reports.paused, reports.running), (true, 1));
        // 只为承接控制而建的 default 计数器不成为新的领取 lane。
        assert_eq!(slots.consumed(), vec![("reports".to_owned(), 2)]);
        slots.apply(&BTreeSet::new(), &BTreeMap::new());
        assert_eq!(slots.available("reports"), 1);
        assert_eq!(slots.available("default"), usize::MAX);
        drop(running);
    }

    #[test]
    fn a_queue_declared_after_it_was_paused_stays_paused_and_becomes_a_lane() {
        let slots = QueueSlots::new(&[]);
        slots.apply(&BTreeSet::from(["mail".to_owned()]), &BTreeMap::new());
        assert!(slots.consumed().is_empty());
        slots.declare("mail", 3);
        assert_eq!(slots.available("mail"), 0);
        assert_eq!(slots.consumed(), vec![("mail".to_owned(), 3)]);
        slots.apply(&BTreeSet::new(), &BTreeMap::new());
        assert_eq!(slots.available("mail"), 3);
    }

    #[test]
    fn a_concurrency_override_applies_until_it_is_withdrawn() {
        let slots = QueueSlots::new(&[QueueSettings::new("reports", 2)]);
        let limits = BTreeMap::from([("reports".to_owned(), 1)]);
        slots.apply(&BTreeSet::new(), &limits);
        let _first = slots.try_acquire(Some("reports")).unwrap();
        assert!(slots.try_acquire(Some("reports")).is_none());
        assert_eq!(slots.limit("reports"), 1);
        let raised = BTreeMap::from([("reports".to_owned(), 5)]);
        slots.apply(&BTreeSet::new(), &raised);
        assert_eq!(slots.available("reports"), 4);
        slots.apply(&BTreeSet::new(), &BTreeMap::new());
        assert_eq!((slots.limit("reports"), slots.available("reports")), (2, 1));
    }
}
