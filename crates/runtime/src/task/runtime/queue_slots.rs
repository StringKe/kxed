use crate::task::sync::{Arc, Mutex, MutexGuard, RwLock};
use crate::task::QueueSettings;
use std::collections::{BTreeMap, BTreeSet};

/// 配置过或被 `#[task(queue)]` 声明过的队列各一个计数器；未单独配置的 `default` 只受全局执行槽约束。
/// 声明在启动注册时追加；运行期控制只改暂停标志与并发上限，被控制却没有计数器的队列补一个不设上限的。
pub(crate) struct QueueSlots(RwLock<BTreeMap<String, Arc<Slot>>>);

struct Slot {
    /// 配置或声明给出的并发；运行期覆盖撤销后回到它。
    configured: usize,
    consume: bool,
    /// 只为承接运行期控制而建，不是一条独立的领取 lane。
    implicit: bool,
    /// 暂停标志、当前并发上限与已占名额合在同一把锁内，保证准入、限流调整与归还单点原子线性化。
    state: Mutex<SlotState>,
}

struct SlotState {
    limit: usize,
    paused: bool,
    used: usize,
}

impl Slot {
    fn new(concurrency: usize, consume: bool, implicit: bool) -> Arc<Self> {
        Arc::new(Self {
            configured: concurrency,
            consume,
            implicit,
            state: Mutex::new(SlotState {
                limit: concurrency,
                paused: false,
                used: 0,
            }),
        })
    }

    fn state(&self) -> MutexGuard<'_, SlotState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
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
            let paused = slot.state().paused;
            declared.state().paused = paused;
            *slot = declared;
        }
    }

    fn get(&self, queue: &str) -> Option<Arc<Slot>> {
        let slots = self.0.read().unwrap_or_else(|error| error.into_inner());
        slots.get(queue).cloned()
    }

    /// `None` 表示不属于任何队列（图 root），总能执行；暂停的队列取不到名额，在执行的不受影响。
    /// 准入在单一锁临界区内以最新 `paused` 与 `limit` 原子判定，绝不按过期快照超发。
    pub fn try_acquire(&self, queue: Option<&str>) -> Option<QueueSlot> {
        let Some(slot) = queue.and_then(|queue| self.get(queue)) else {
            return Some(QueueSlot(None));
        };
        let mut state = slot.state();
        if state.paused || state.used >= state.limit {
            return None;
        }
        state.used += 1;
        drop(state);
        Some(QueueSlot(Some(slot)))
    }

    /// 队列剩余名额；未配置的队列不设上限，暂停的队列为 0。
    pub fn available(&self, queue: &str) -> usize {
        self.get(queue).map_or(usize::MAX, |slot| {
            let state = slot.state();
            if state.paused {
                return 0;
            }
            state.limit.saturating_sub(state.used)
        })
    }

    /// 队列当前的并发上限；未配置的队列不设上限。
    pub fn limit(&self, queue: &str) -> usize {
        self.get(queue)
            .map_or(usize::MAX, |slot| slot.state().limit)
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
            let limit = limits.get(name).copied().unwrap_or(slot.configured);
            let mut state = slot.state();
            let prev_paused = std::mem::replace(&mut state.paused, pause);
            let prev_limit = std::mem::replace(&mut state.limit, limit);
            opened |= prev_paused && !pause;
            opened |= prev_limit < limit;
        }
        opened
    }

    pub fn states(&self) -> Vec<QueueSlotState> {
        let slots = self.0.read().unwrap_or_else(|error| error.into_inner());
        slots
            .iter()
            .map(|(name, slot)| {
                let state = slot.state();
                QueueSlotState {
                    name: name.clone(),
                    paused: state.paused,
                    concurrency: state.limit,
                    configured: slot.configured,
                    consume: slot.consume,
                    running: state.used,
                }
            })
            .collect()
    }
}

impl Drop for QueueSlot {
    fn drop(&mut self) {
        if let Some(slot) = self.0.take() {
            let mut state = slot.state();
            debug_assert!(state.used > 0);
            state.used = state.used.saturating_sub(1);
        }
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::QueueSlots;
    use crate::task::QueueSettings;
    use loom::sync::Arc;
    use loom::thread;
    use std::collections::{BTreeMap, BTreeSet};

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

    /// 两席已满时先降上限到 1 再释放一席，并发在途申请绝不能按旧快照 2 超发，释放全部后收敛到 1。
    #[test]
    fn lowering_limit_before_release_never_admits_against_stale_limit() {
        loom::model(|| {
            let slots = Arc::new(QueueSlots::new(&[QueueSettings::new("reports", 2)]));
            let held_a = slots.try_acquire(Some("reports")).unwrap();
            let held_b = slots.try_acquire(Some("reports")).unwrap();

            let lower_and_release = {
                let slots = slots.clone();
                thread::spawn(move || {
                    let limits = BTreeMap::from([("reports".to_owned(), 1)]);
                    slots.apply(&BTreeSet::new(), &limits);
                    drop(held_a);
                })
            };
            let claimer = {
                let slots = slots.clone();
                thread::spawn(move || slots.try_acquire(Some("reports")))
            };

            lower_and_release.join().unwrap();
            let admitted = claimer.join().unwrap();
            assert!(admitted.is_none());
            assert_eq!(slots.limit("reports"), 1);
            assert_eq!(slots.available("reports"), 0);
            assert_eq!(slots.states()[0].running, 1);

            drop(held_b);
            assert_eq!(slots.available("reports"), 1);
            assert_eq!(slots.states()[0].running, 0);
        });
    }

    /// 占用为 1 时并发降上限到 1 与新申请：若新申请线性化在降上限前可合法在途，但之后不再放行并最终收敛到 1。
    #[test]
    fn concurrent_limit_drop_and_acquire_preserve_in_flight_and_converge() {
        loom::model(|| {
            let slots = Arc::new(QueueSlots::new(&[QueueSettings::new("reports", 2)]));
            let held_a = slots.try_acquire(Some("reports")).unwrap();

            let lower = {
                let slots = slots.clone();
                thread::spawn(move || {
                    let limits = BTreeMap::from([("reports".to_owned(), 1)]);
                    slots.apply(&BTreeSet::new(), &limits);
                })
            };
            let claimer = {
                let slots = slots.clone();
                thread::spawn(move || slots.try_acquire(Some("reports")))
            };

            lower.join().unwrap();
            let held_b = claimer.join().unwrap();
            assert_eq!(slots.limit("reports"), 1);
            assert_eq!(slots.available("reports"), 0);
            assert!(slots.try_acquire(Some("reports")).is_none());

            drop(held_a);
            if held_b.is_some() {
                assert_eq!(slots.available("reports"), 0);
                assert!(slots.try_acquire(Some("reports")).is_none());
            } else {
                assert_eq!(slots.available("reports"), 1);
            }
            drop(held_b);
            assert_eq!(slots.available("reports"), 1);
            assert_eq!(slots.states()[0].running, 0);
        });
    }
}

#[cfg(test)]
#[path = "queue_slots_tests.rs"]
mod queue_slots_tests;
