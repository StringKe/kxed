use super::QueueSlot;
use crate::entry::{Entry, WorkItem};
use crate::{TaskId, TaskPriority};
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::sync::Arc;
use tokio::time::Instant;

/// 每个队列按优先级分三条 FIFO，出队先高后低；同一优先级在各队列间轮流，队列名额用尽时跳过它，
/// 同一队列同一优先级内保持接纳顺序。`None` 队列是不受队列并发约束的图 root。
#[derive(Default)]
pub(super) struct ReadyQueue {
    lanes: Vec<(Option<&'static str>, [VecDeque<TaskId>; 3])>,
    turn: usize,
    entries: HashMap<TaskId, Arc<Entry>>,
    /// 排队项最早截止时刻的下界：只在入队时下调，移除后不回升，扫描后才按剩余项重算。
    /// 下界之前没有项可能过期，调度循环因此不必每轮全量扫描。
    deadline_floor: Option<Instant>,
}

fn level(priority: TaskPriority) -> usize {
    match priority {
        TaskPriority::High => 0,
        TaskPriority::Normal => 1,
        TaskPriority::Low => 2,
    }
}

impl ReadyQueue {
    pub fn push(&mut self, entry: Arc<Entry>) {
        let queued: usize = self.orders().map(VecDeque::len).sum();
        if queued > self.entries.len().saturating_mul(2).saturating_add(64) {
            for (_, orders) in &mut self.lanes {
                for order in orders {
                    order.retain(|id| self.entries.contains_key(id));
                }
            }
        }
        if let Some(deadline) = entry.queued_deadline() {
            self.deadline_floor = Some(self.deadline_floor.map_or(deadline, |f| f.min(deadline)));
        }
        let index = match self
            .lanes
            .iter()
            .position(|(queue, _)| *queue == entry.queue)
        {
            Some(index) => index,
            None => {
                self.lanes.push((entry.queue, Default::default()));
                self.lanes.len() - 1
            }
        };
        self.lanes[index].1[level(entry.priority)].push_back(entry.id);
        self.entries.insert(entry.id, entry);
    }

    fn orders(&self) -> impl Iterator<Item = &VecDeque<TaskId>> {
        self.lanes.iter().flat_map(|(_, orders)| orders.iter())
    }

    pub fn remove(&mut self, id: TaskId) {
        self.entries.remove(&id);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn drain(&mut self) -> impl Iterator<Item = Arc<Entry>> + '_ {
        self.deadline_floor = None;
        self.entries.drain().map(|(_, entry)| entry)
    }

    /// `admit` 为队列取一个执行名额，取不到时这个队列的项留在原位。
    pub fn pop(
        &mut self,
        mut admit: impl FnMut(Option<&'static str>) -> Option<QueueSlot>,
    ) -> Option<(Arc<Entry>, WorkItem, QueueSlot)> {
        let count = self.lanes.len();
        for level in 0..3 {
            for step in 0..count {
                let index = (self.turn + step) % count;
                let (queue, orders) = &mut self.lanes[index];
                let order = &mut orders[level];
                while order
                    .front()
                    .is_some_and(|id| !self.entries.contains_key(id))
                {
                    order.pop_front();
                }
                if order.is_empty() {
                    continue;
                }
                let Some(slot) = admit(*queue) else {
                    continue;
                };
                while let Some(id) = order.pop_front() {
                    let Some(entry) = self.entries.remove(&id) else {
                        continue;
                    };
                    if let Some(work) = entry.take_ready_work() {
                        self.turn = index + 1;
                        return Some((entry, work, slot));
                    }
                }
            }
        }
        None
    }

    pub fn expire_due(&mut self, now: Instant) -> Vec<Arc<Entry>> {
        if self.deadline_floor.is_none_or(|floor| floor > now) {
            return Vec::new();
        }
        let ids = self
            .entries
            .iter()
            .filter_map(|(id, entry)| {
                entry
                    .queued_deadline()
                    .is_some_and(|deadline| deadline <= now)
                    .then_some(*id)
            })
            .collect::<Vec<_>>();
        let expired = ids
            .into_iter()
            .filter_map(|id| self.entries.remove(&id))
            .collect();
        self.deadline_floor = self
            .entries
            .values()
            .filter_map(|entry| entry.queued_deadline())
            .min();
        expired
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.deadline_floor
    }
}

#[derive(Default)]
pub(super) struct ScheduledQueue {
    order: BinaryHeap<Reverse<ScheduleKey>>,
    entries: HashMap<TaskId, Arc<Entry>>,
}

impl ScheduledQueue {
    pub fn push(&mut self, due: Instant, entry: Arc<Entry>) {
        if self.order.len() > self.entries.len().saturating_mul(2).saturating_add(64) {
            self.order = self
                .order
                .drain()
                .filter(|key| self.entries.contains_key(&key.0.id))
                .collect();
        }
        self.order.push(Reverse(ScheduleKey { due, id: entry.id }));
        self.entries.insert(entry.id, entry);
    }

    pub fn remove(&mut self, id: TaskId) {
        self.entries.remove(&id);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn drain(&mut self) -> impl Iterator<Item = Arc<Entry>> + '_ {
        self.entries.drain().map(|(_, entry)| entry)
    }

    /// 取出 due 时刻晚于 `deadline` 的定时项：drain 窗口内跑不完的那些，
    /// 只能就地结算；窗口内的留在队列里等着被正常提升。
    pub fn drain_beyond(&mut self, deadline: Instant) -> Vec<Arc<Entry>> {
        take_beyond(&self.order, &mut self.entries, deadline)
    }

    pub fn pop_due(&mut self, now: Instant) -> Option<(Arc<Entry>, WorkItem)> {
        loop {
            let key = self.order.peek()?.0;
            if key.due > now {
                return None;
            }
            self.order.pop();
            let Some(entry) = self.entries.remove(&key.id) else {
                continue;
            };
            if let Some(work) = entry.take_scheduled_work() {
                return Some((entry, work));
            }
        }
    }

    pub fn next_due(&mut self) -> Option<Instant> {
        while self
            .order
            .peek()
            .is_some_and(|key| !self.entries.contains_key(&key.0.id))
        {
            self.order.pop();
        }
        self.order.peek().map(|key| key.0.due)
    }
}

#[derive(Default)]
pub(super) struct RetryQueue {
    order: BinaryHeap<Reverse<ScheduleKey>>,
    entries: HashMap<TaskId, Arc<Entry>>,
}

impl RetryQueue {
    pub fn push(&mut self, due: Instant, entry: Arc<Entry>) {
        self.order.push(Reverse(ScheduleKey { due, id: entry.id }));
        self.entries.insert(entry.id, entry);
    }

    pub fn remove(&mut self, id: TaskId) {
        self.entries.remove(&id);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn drain(&mut self) -> impl Iterator<Item = Arc<Entry>> + '_ {
        self.entries.drain().map(|(_, entry)| entry)
    }

    /// 取出下一次 attempt 晚于 `deadline` 的重试项：这个进程退出前轮不到它们。
    pub fn drain_beyond(&mut self, deadline: Instant) -> Vec<Arc<Entry>> {
        take_beyond(&self.order, &mut self.entries, deadline)
    }

    pub fn promote_due(&mut self, now: Instant) -> Vec<Arc<Entry>> {
        let mut ready = Vec::new();
        while let Some(key) = self.order.peek().map(|key| key.0) {
            if key.due > now {
                break;
            }
            self.order.pop();
            let Some(entry) = self.entries.remove(&key.id) else {
                continue;
            };
            if entry.queue_retry() {
                ready.push(entry);
            }
        }
        ready
    }

    pub fn next_due(&mut self) -> Option<Instant> {
        while self
            .order
            .peek()
            .is_some_and(|key| !self.entries.contains_key(&key.0.id))
        {
            self.order.pop();
        }
        self.order.peek().map(|key| key.0.due)
    }
}

fn take_beyond(
    order: &BinaryHeap<Reverse<ScheduleKey>>,
    entries: &mut HashMap<TaskId, Arc<Entry>>,
    deadline: Instant,
) -> Vec<Arc<Entry>> {
    let ids = order
        .iter()
        .filter(|key| key.0.due > deadline)
        .map(|key| key.0.id)
        .collect::<Vec<_>>();
    ids.into_iter()
        .filter_map(|id| entries.remove(&id))
        .collect()
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct ScheduleKey {
    due: Instant,
    id: TaskId,
}

impl Ord for ScheduleKey {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.due, self.id).cmp(&(other.due, other.id))
    }
}

impl PartialOrd for ScheduleKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
