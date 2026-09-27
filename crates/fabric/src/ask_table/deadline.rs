use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::hash::Hash;
use std::time::{Duration, Instant};

/// 约 30 年：调用方用 `Duration::MAX` 表达不设超时时截到这里，`Instant` 加法溢出会 panic。
const MAX_DEADLINE: Duration = Duration::from_secs(30 * 365 * 24 * 60 * 60);

pub(super) fn deadline_after(timeout: Duration) -> Instant {
    Instant::now() + timeout.min(MAX_DEADLINE)
}

pub(super) trait HasDeadline {
    fn deadline(&self) -> Instant;
}

pub(super) struct DeadlineMap<K, V> {
    slots: HashMap<K, V>,
    deadlines: BinaryHeap<Reverse<(Instant, K)>>,
    stale_allowance: usize,
}

impl<K, V> DeadlineMap<K, V>
where
    K: Clone + Eq + Hash + Ord,
    V: HasDeadline,
{
    pub(super) fn new(stale_allowance: usize) -> Self {
        Self {
            slots: HashMap::new(),
            deadlines: BinaryHeap::new(),
            stale_allowance,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.slots.len()
    }

    pub(super) fn insert(&mut self, key: K, value: V) {
        self.deadlines
            .push(Reverse((value.deadline(), key.clone())));
        self.slots.insert(key, value);
        self.compact_if_needed();
    }

    pub(super) fn get(&self, key: &K) -> Option<&V> {
        self.slots.get(key)
    }

    pub(super) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.slots.get_mut(key)
    }

    pub(super) fn remove(&mut self, key: &K) -> Option<V> {
        let value = self.slots.remove(key);
        self.compact_if_needed();
        value
    }

    pub(super) fn extract_if(&mut self, predicate: impl FnMut(&K, &mut V) -> bool) -> Vec<V> {
        let values = self
            .slots
            .extract_if(predicate)
            .map(|(_, value)| value)
            .collect();
        self.compact_if_needed();
        values
    }

    pub(super) fn expired(&mut self, now: Instant) -> Vec<V> {
        let mut expired = Vec::new();
        while self
            .deadlines
            .peek()
            .is_some_and(|Reverse((deadline, _))| *deadline <= now)
        {
            let Reverse((deadline, key)) = self.deadlines.pop().expect("deadline was present");
            if self
                .slots
                .get(&key)
                .is_some_and(|slot| slot.deadline() == deadline)
            {
                expired.push(self.slots.remove(&key).expect("deadline slot was present"));
            }
        }
        expired
    }

    pub(super) fn drain(&mut self) -> Vec<V> {
        self.deadlines.clear();
        self.slots.drain().map(|(_, value)| value).collect()
    }

    fn compact_if_needed(&mut self) {
        let limit = self
            .slots
            .len()
            .saturating_mul(2)
            .saturating_add(self.stale_allowance);
        if self.deadlines.len() <= limit {
            return;
        }
        self.deadlines = self
            .slots
            .iter()
            .map(|(key, value)| Reverse((value.deadline(), key.clone())))
            .collect();
    }
}
